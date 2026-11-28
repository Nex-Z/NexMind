use futures_util::StreamExt;
use reqwest::{Client, Url, header::HeaderValue};
use serde_json::{Value, json};
use std::time::Duration;
pub(crate) type Failure = String;

pub(crate) fn address(raw: &str) -> Result<Url, Failure> {
    let url = Url::parse(raw).map_err(|_| "MCP 服务器地址无效")?;
    let local = url.host_str().is_some_and(|h| {
        h == "localhost"
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if !url.has_host()
        || !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err("请提供 HTTPS 或本机 HTTP 地址，凭据不能放入地址".into());
    }
    Ok(url)
}
struct Session {
    client: Client,
    url: Url,
    session: Option<HeaderValue>,
    version: String,
}
impl Session {
    fn new(raw: &str) -> Result<Self, Failure> {
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            url: address(raw)?,
            session: None,
            version: "2025-03-26".into(),
        })
    }
    async fn request(
        &mut self,
        id: Option<i64>,
        method: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        let mut body = json!({"jsonrpc":"2.0","method":method,"params":params});
        if let Some(id) = id {
            body["id"] = json!(id);
        }
        let mut request = self
            .client
            .post(self.url.clone())
            .header("accept", "application/json, text/event-stream");
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        if method != "initialize" {
            request = request.header("MCP-Protocol-Version", &self.version);
        }
        let res = request
            .json(&body)
            .send()
            .await
            .map_err(|_| "无法连接到 MCP 服务器或请求超时")?;
        if !res.status().is_success() {
            return Err(format!("MCP 服务器返回 HTTP {}", res.status().as_u16()));
        }
        let Some(id) = id else { return Ok(Value::Null) };
        if method == "initialize" {
            self.session = res.headers().get("Mcp-Session-Id").cloned();
        }
        let content = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next();
        let sse = match content {
            Some("text/event-stream") => true,
            Some("application/json") => false,
            _ => return Err("MCP 响应内容类型无效".into()),
        };
        let mut stream = res.bytes_stream();
        let mut bytes = Vec::new();
        let mut cursor = 0;
        let mut data = String::new();
        let mut total = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| "MCP 响应流中断")?;
            total += chunk.len();
            if total > 1024 * 1024 {
                return Err("MCP 响应超过 1 MiB".into());
            }
            bytes.extend_from_slice(&chunk);
            if sse {
                while let Some(end) = bytes[cursor..].iter().position(|b| *b == b'\n') {
                    let line = std::str::from_utf8(&bytes[cursor..cursor + end])
                        .map_err(|_| "MCP 响应编码无效")?
                        .trim_end_matches('\r');
                    cursor += end + 1;
                    if line.is_empty() && !data.is_empty() {
                        let value = serde_json::from_str(data.trim_end())
                            .map_err(|_| "MCP SSE 事件格式无效")?;
                        data.clear();
                        if let Some(result) = answer(value, id)? {
                            return Ok(result);
                        }
                    } else if let Some(line) = line.strip_prefix("data:") {
                        data.push_str(line.trim_start_matches(' '));
                        data.push('\n');
                    }
                }
                bytes.drain(..cursor);
                cursor = 0;
            }
        }
        if sse {
            return Err("MCP 流结束前没有返回对应结果".into());
        }
        answer(
            serde_json::from_slice(&bytes).map_err(|_| "MCP 响应格式无效")?,
            id,
        )?
        .ok_or_else(|| "MCP 响应编号不匹配".into())
    }
    async fn init(&mut self) -> Result<(), Failure> {
        let value=self.request(Some(1),"initialize",json!({"protocolVersion":self.version,"capabilities":{},"clientInfo":{"name":"nexmind","version":env!("CARGO_PKG_VERSION")}})).await?;
        let version = value["protocolVersion"]
            .as_str()
            .filter(|v| matches!(*v, "2025-03-26" | "2025-06-18" | "2025-11-25"))
            .ok_or("不兼容的 MCP 协议版本")?;
        if !value["capabilities"]["tools"].is_object() {
            return Err("该 MCP 服务器未提供工具".into());
        }
        self.version = version.into();
        self.request(None, "notifications/initialized", json!({}))
            .await?;
        Ok(())
    }
    async fn close(&self) {
        if let Some(id) = &self.session {
            let _ = self
                .client
                .delete(self.url.clone())
                .timeout(Duration::from_secs(2))
                .header("Mcp-Session-Id", id)
                .header("MCP-Protocol-Version", &self.version)
                .send()
                .await;
        }
    }
}
fn answer(value: Value, id: i64) -> Result<Option<Value>, Failure> {
    if value["jsonrpc"] != "2.0" || value["id"].as_i64() != Some(id) {
        return Ok(None);
    }
    if let Some(error) = value.get("error") {
        return Err(format!("MCP 请求失败 ({})", error["code"]));
    }
    value
        .get("result")
        .cloned()
        .map(Some)
        .ok_or_else(|| "MCP 响应缺少结果".into())
}
pub async fn discover(url: &str) -> Result<Vec<Value>, Failure> {
    let mut conn = Session::new(url)?;
    let result=async {
        conn.init().await?;
        let mut tools = Vec::new();
        let mut cursors = std::collections::HashSet::new();
        let mut args = json!({});
        for page in 0..100 {
            let result=conn.request(Some(2+page),"tools/list",args).await?;
            for entry in result["tools"].as_array().ok_or("MCP 工具列表格式无效")?{
                if entry.pointer("/_meta/ui/visibility").and_then(Value::as_array)
                    .is_some_and(|list| !list.iter().any(|role| role == "model")) {
                    continue;
                }
                let name=entry["name"].as_str().ok_or("MCP 工具名称无效")?;
                if name.is_empty()||name.len()>128||!name.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b))||!entry["inputSchema"].is_object(){return Err("MCP 工具定义无效".into());}
                if tools.len()>=2000{return Err("MCP 工具列表超过 2000 项".into());}
                tools.push(json!({"name":name,"description":entry["description"].as_str().unwrap_or("").chars().take(1024).collect::<String>(),"inputSchema":entry["inputSchema"]}));
            }
            let Some(next) = result.get("nextCursor") else { return Ok(tools) };
            let cursor = next.as_str().filter(|s| !s.is_empty()).ok_or("MCP 工具分页标记无效")?;
            if !cursors.insert(cursor.to_owned()) {
                return Err("MCP 工具分页标记重复".into());
            }
            args = json!({"cursor":cursor});
        }
        Err("MCP 工具列表分页过多".into())
    }.await;
    conn.close().await;
    result
}
pub(crate) async fn invoke(
    url: &str,
    tool: &str,
    args: Value,
    authorized: impl FnOnce() -> bool,
) -> Result<Value, Failure> {
    let mut conn = Session::new(url)?;
    let result = async {
        conn.init().await?;
        if !authorized() {
            return Err("此 Bot 的工具授权已撤销或回合已结束".into());
        }
        let result = conn
            .request(Some(2), "tools/call", json!({"name":tool,"arguments":args}))
            .await?;
        let valid_content = result["content"].as_array().is_some_and(|items| {
            items.iter().all(|item| {
                item["type"].is_string() && (item["type"] != "text" || item["text"].is_string())
            })
        });
        if !valid_content || result.get("isError").is_some_and(|v| !v.is_boolean()) {
            return Err("工具返回格式无效，执行结果未确认".into());
        }
        Ok(result)
    }
    .await;
    conn.close().await;
    result
}
