//! Wi-Fi SoftAP TCP transport (`10.19.96.1:5050` default).

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

use crate::error::LoupeError;

pub const DEFAULT_WIFI_ADDR: &str = "10.19.96.1:5050";

pub struct WifiTransport {
    stream: TcpStream,
}

pub struct WifiReader(OwnedReadHalf);

pub struct WifiWriter(OwnedWriteHalf);

impl WifiTransport {
    pub async fn connect(addr: &str) -> Result<Self, LoupeError> {
        let stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(addr))
            .await
            .map_err(|_| LoupeError::Transport(format!("Wi-Fi connect timeout to {addr}")))?
            .map_err(|e| LoupeError::Transport(format!("Wi-Fi connect to {addr} failed: {e}")))?;
        let _ = stream.set_nodelay(true);
        Ok(Self { stream })
    }

    pub fn into_split(self) -> (WifiReader, WifiWriter) {
        let (rx, tx) = self.stream.into_split();
        (WifiReader(rx), WifiWriter(tx))
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        self.stream
            .write_all(data)
            .await
            .map_err(|e| LoupeError::Transport(format!("Wi-Fi write failed: {e}")))
    }

    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        self.stream
            .read_exact(buf)
            .await
            .map_err(|e| LoupeError::Transport(format!("Wi-Fi read failed: {e}")))?;
        Ok(())
    }
}

impl WifiReader {
    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        self.0
            .read_exact(buf)
            .await
            .map_err(|e| LoupeError::Transport(format!("Wi-Fi read failed: {e}")))?;
        Ok(())
    }
}

impl WifiWriter {
    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        self.0
            .write_all(data)
            .await
            .map_err(|e| LoupeError::Transport(format!("Wi-Fi write failed: {e}")))
    }
}
