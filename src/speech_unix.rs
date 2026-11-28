use super::*;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

#[cfg(target_os = "macos")]
fn engine() -> Option<PathBuf> {
    let path = PathBuf::from("/usr/bin/say");
    path.is_file().then_some(path)
}
#[cfg(not(target_os = "macos"))]
fn engine() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let search = std::env::var_os("PATH")?;
    for tool in ["espeak-ng", "espeak"] {
        for dir in std::env::split_paths(&search).filter(|p| p.is_absolute()) {
            let path = dir.join(tool);
            if path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            {
                return Some(path);
            }
        }
    }
    None
}
pub(super) fn voices() -> SpeechResult<Vec<Voice>> {
    let Some(bin) = engine() else {
        return Ok(Vec::new());
    };
    let mut cmd = Command::new(bin);
    #[cfg(target_os = "macos")]
    cmd.args(["-v", "?"]);
    #[cfg(not(target_os = "macos"))]
    cmd.arg("--voices");
    let output = cmd.stdin(Stdio::null()).output()?;
    if !output.status.success() {
        return Err("无法列出系统声音".into());
    }
    let mut voices = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines().take(4096) {
        #[cfg(target_os = "macos")]
        {
            if let Some((left, sample)) = line.split_once('#')
                && let Some((name, lang)) = left.trim_end().rsplit_once(char::is_whitespace)
            {
                let id = name.trim().to_owned();
                voices.push(Voice {
                    id: id.clone(),
                    label: id,
                    description: format!("{} — {}", lang, sample.trim()),
                });
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut fields = line.split_whitespace();
            if fields.next().is_some_and(|f| f.parse::<u16>().is_ok())
                && let (Some(lang), Some(_), Some(name), Some(file)) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
            {
                voices.push(Voice {
                    id: file.to_string(),
                    label: name.replace('_', " "),
                    description: lang.to_owned(),
                });
            }
        }
    }
    Ok(voices)
}
pub(super) fn speak(
    text: &str,
    selected: Option<&str>,
    stop: &AtomicBool,
    output: Option<&std::path::Path>,
) -> SpeechResult<()> {
    let bin = engine().ok_or("系统朗读不可用，请安装 eSpeak NG 或启用系统声音")?;
    let mut command = Command::new(bin);
    if let Some(id) = selected {
        if !voices()?.iter().any(|v| v.id == id) {
            return Err("所选系统声音已不可用".into());
        }
        command.args(["-v", id]);
    }
    if let Some(path) = output {
        #[cfg(target_os = "macos")]
        command.arg("-o").arg(path).arg("--data-format=LEI16@22050");
        #[cfg(not(target_os = "macos"))]
        command.arg("-w").arg(path);
    }
    let start = std::time::Instant::now();
    let mut file = tempfile::tempfile()?;
    file.write_all(text.as_bytes())?;
    std::io::Seek::rewind(&mut file)?;
    #[cfg(not(target_os = "macos"))]
    command.arg("--stdin");
    let mut child = command
        .stdin(Stdio::from(file))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    loop {
        let timeout = output.is_some() && start.elapsed() > Duration::from_secs(30);
        if stop.load(Ordering::Acquire) || timeout {
            let _ = child.kill();
            child.wait()?;
            if timeout {
                return Err("朗读合成超时".into());
            }
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err("系统朗读失败，请检查音频设备".into());
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}
