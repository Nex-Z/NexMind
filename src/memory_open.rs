use crate::{
    Workspace,
    memory_files::{Error, Result},
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use std::{
    io,
    path::{Path, PathBuf},
};
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Folder,
    Obsidian,
}
impl Target {
    fn address(&self, path: &Path) -> io::Result<std::ffi::OsString> {
        Ok(match self {
            Self::Folder => path.as_os_str().to_owned(),
            Self::Obsidian => {
                let path = path.to_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "目录名称不能转换为应用链接")
                })?;
                format!(
                    "obsidian://open?path={}",
                    utf8_percent_encode(path, COMPONENT)
                )
                .into()
            }
        })
    }
    pub fn open(self, path: &Path) -> io::Result<()> {
        let target = self.address(path)?;
        #[cfg(windows)]
        {
            open::that_detached(target)
        }
        #[cfg(not(windows))]
        {
            open::that(target)
        }
    }
}
impl Workspace {
    pub fn memory_folder(&self, bot: i64) -> Result<PathBuf> {
        self.memory_dir(bot, "", true)?.ok_or(Error::Path)?;
        Ok(std::path::absolute(self.memory_root(bot)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_targets_identify_only_the_selected_bots_directory() {
        let path = Path::new("/tmp/Nex Mind/笔记 #1");
        assert_eq!(Target::Folder.address(path).unwrap(), path.as_os_str());
        assert_eq!(
            Target::Obsidian.address(path).unwrap(),
            "obsidian://open?path=%2Ftmp%2FNex%20Mind%2F%E7%AC%94%E8%AE%B0%20%231"
        );
    }
}
