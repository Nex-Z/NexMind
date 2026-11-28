use crate::{Workspace, room::mention_boundary};
use markdown::mdast::Node;
use rusqlite::Result;

#[derive(Clone)]
pub struct Choice {
    pub bot: Option<i64>,
    pub name: String,
    pub detail: String,
}

impl Workspace {
    pub fn mention_choices(&self, room: i64) -> Result<Vec<Choice>> {
        let mut query = self.0.prepare(
            "SELECT b.id,b.name,coalesce(p.title,'') FROM channel_members m
             JOIN visible_bots b ON m.bot=b.id LEFT JOIN bot_profiles p ON p.bot=b.id
             WHERE m.channel=(SELECT room FROM room_threads WHERE id=?) ORDER BY m.rowid",
        )?;
        let members = query
            .query_map([room], |row| {
                Ok(Choice {
                    bot: Some(row.get(0)?),
                    name: row.get(1)?,
                    detail: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let mut choices = vec![Choice {
            bot: None,
            name: "everyone".into(),
            detail: format!("全部 {} 名成员", members.len()),
        }];
        choices.extend(members);
        Ok(choices)
    }
}

fn code_at(node: &Node, at: usize) -> bool {
    if node
        .position()
        .is_some_and(|p| at < p.start.offset || at >= p.end.offset)
    {
        return false;
    }
    matches!(node, Node::Code(_) | Node::InlineCode(_))
        || node
            .children()
            .is_some_and(|nodes| nodes.iter().any(|child| code_at(child, at)))
}

pub fn query_at(text: &str, caret: usize) -> Option<(usize, &str)> {
    let head = text.get(..caret)?;
    let at = head.rfind('@')?;
    let query = &head[at + 1..];
    if !mention_boundary(head, at) || query.contains('\n') || query.encode_utf16().count() > 24 {
        return None;
    }
    let line = head[..at].rsplit('\n').next().unwrap_or_default();
    if line.starts_with("    ") || line.starts_with('\t') {
        return None;
    }
    if (text.contains('`') || text.contains("~~~"))
        && markdown::to_mdast(text, &Default::default()).is_ok_and(|tree| code_at(&tree, at))
    {
        return None;
    }
    Some((at, query))
}

pub fn filter(choices: &mut Vec<Choice>, query: &str) {
    let lower = query.trim().to_lowercase();
    if query.ends_with(' ') && choices.iter().any(|row| row.name.to_lowercase() == lower) {
        choices.clear();
    } else {
        choices.retain(|row| row.name.to_lowercase().contains(&lower));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_query_preserves_cursor_and_skips_code() {
        let text = "🚲【@评审】后缀";
        assert_eq!(query_at(text, text.find('】').unwrap()), Some((7, "评审")));
        for text in ["mail@A", "    @A", "~invalid@A", "~~~\n@A", "`inside @A`"] {
            assert!(query_at(text, text.find("@A").unwrap() + 2).is_none());
        }
        assert!(query_at(&format!("@{}", "🚲".repeat(13)), 53).is_none());
    }
}
