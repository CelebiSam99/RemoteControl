//! Çerçeveleme: u32 (big endian) uzunluk + bincode.
use crate::proto::MAX_MSG;
use anyhow::{bail, Result};
use bincode::Options;
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

fn opts() -> impl bincode::Options {
    bincode::DefaultOptions::new().with_limit(MAX_MSG as u64).allow_trailing_bytes()
}

/// Mesajı yazar, yazılan bayt sayısını döndürür.
pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, m: &T) -> Result<usize> {
    let body = opts().serialize(m)?;
    if body.len() > MAX_MSG {
        bail!("mesaj çok büyük");
    }
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_be_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    w.flush().await?;
    Ok(buf.len())
}

pub async fn read_msg_len<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<(T, usize)> {
    let mut lb = [0u8; 4];
    r.read_exact(&mut lb).await?;
    let len = u32::from_be_bytes(lb) as usize;
    if len > MAX_MSG {
        bail!("mesaj çok büyük ({len})");
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    let v = opts().deserialize(&body)?;
    Ok((v, len + 4))
}

pub async fn read_msg<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<T> {
    Ok(read_msg_len(r).await?.0)
}

pub async fn read_msg_timeout<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R, secs: u64) -> Result<T> {
    match tokio::time::timeout(Duration::from_secs(secs), read_msg(r)).await {
        Ok(v) => v,
        Err(_) => bail!("zaman aşımı"),
    }
}
