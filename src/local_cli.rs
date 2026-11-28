use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command};
pub(crate) fn local_executable(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut folders: Vec<_> = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    if let Some(base) = directories::BaseDirs::new() {
        folders.push(base.home_dir().join(".local/bin"));
    }
    folders
        .into_iter()
        .map(|p| p.join(&file))
        .find(|p| p.is_file())
}

pub(crate) async fn probe_output(
    mut command: Command,
    args: &[&str],
    include_errors: bool,
) -> Option<(bool, Vec<u8>)> {
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if include_errors {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .env_remove("NEXMIND_MODEL_API_KEY")
        .env_remove("NEXMIND_MODEL_BASE_URL")
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take();
    tokio::time::timeout(Duration::from_secs(8), async move {
        let mut bytes = Vec::new();
        let mut errors = Vec::new();
        let mut bounded = stdout.take(65537);
        tokio::try_join!(bounded.read_to_end(&mut bytes), async {
            match stderr {
                Some(pipe) => pipe.take(65537).read_to_end(&mut errors).await,
                None => Ok(0),
            }
        })
        .ok()?;
        if bytes.len() + errors.len() > 65536 {
            return None;
        }
        if !errors.is_empty() {
            bytes.push(b'\n');
            bytes.extend(errors);
        }
        Some((child.wait().await.ok()?.success(), bytes))
    })
    .await
    .ok()
    .flatten()
}
