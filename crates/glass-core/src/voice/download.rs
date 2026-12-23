use anyhow::{Context, Result, anyhow};
use futures::StreamExt;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

/// How a downloaded file proves that it is the right one.
pub enum Expect {
    /// The first bytes of the format
    Magic(&'static [u8]),
    /// The SHA-256 of the whole file, in lowercase hex
    Sha256(&'static str),
}

/// Downloads `url` to `dest`. The file only appears under its real name once it is complete and
/// checked, so an interrupted or altered download is never loaded.
pub async fn download_file(
    url: &str,
    dest: &Path,
    expect: Expect,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<u64> {
    let dir = dest
        .parent()
        .ok_or_else(|| anyhow!("No folder to save to"))?;
    tokio::fs::create_dir_all(dir).await?;
    let mut partial = dest.as_os_str().to_owned();
    partial.push(".part");

    let resp = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()?
        .get(url)
        .send()
        .await
        .context("The download server is not reachable")?
        .error_for_status()?;
    let total = resp.content_length().unwrap_or(0);
    let result: Result<u64> = async {
        let mut file = tokio::fs::File::create(&partial).await?;
        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let (mut done, mut last_report) = (0u64, Instant::now());
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if let Expect::Magic(magic) = expect {
                if done == 0 && !chunk.starts_with(magic) {
                    return Err(anyhow!("The downloaded file has the wrong format"));
                }
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if last_report.elapsed().as_millis() > 400 {
                on_progress(done, total);
                last_report = Instant::now();
            }
        }
        file.flush().await?;
        if total > 0 && done != total {
            return Err(anyhow!("Download stopped early ({done} of {total} bytes)"));
        }
        if let Expect::Sha256(want) = expect {
            if format!("{:x}", hasher.finalize()) != want {
                return Err(anyhow!(
                    "The downloaded file is not the expected one, so it was deleted"
                ));
            }
        }
        tokio::fs::rename(&partial, dest).await?;
        Ok(done)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}
