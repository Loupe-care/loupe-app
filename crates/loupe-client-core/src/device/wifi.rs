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
        let stream = tokio::time::timeout(Duration::from_secs(8), connect_tcp(addr))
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

#[cfg(target_os = "ios")]
async fn connect_tcp(addr: &str) -> std::io::Result<TcpStream> {
    use std::net::SocketAddr;
    use std::os::fd::AsRawFd;
    use tokio::net::TcpSocket;

    if let Ok(SocketAddr::V4(v4)) = addr.parse::<SocketAddr>() {
        if v4.ip().is_private() || v4.ip().is_link_local() {
            let sock = TcpSocket::new_v4()?;
            let fd = sock.as_raw_fd();
            // Bind directly to Wi-Fi interface (en0) so iOS Connectivity Assist / Cellular / VPN
            // cannot hijack or drop the no-internet SoftAP TCP session.
            let ifindex = unsafe { libc::if_nametoindex(b"en0\0".as_ptr() as *const libc::c_char) };
            if ifindex != 0 {
                let _ = unsafe {
                    libc::setsockopt(
                        fd,
                        libc::IPPROTO_IP,
                        libc::IP_BOUND_IF,
                        &ifindex as *const libc::c_uint as *const libc::c_void,
                        std::mem::size_of::<libc::c_uint>() as libc::socklen_t,
                    )
                };
            }
            let one: libc::c_int = 1;
            let _ = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_KEEPALIVE,
                    &one as *const libc::c_int as *const libc::c_void,
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                )
            };
            return sock.connect(SocketAddr::V4(v4)).await;
        }
    }
    TcpStream::connect(addr).await
}

#[cfg(not(target_os = "ios"))]
async fn connect_tcp(addr: &str) -> std::io::Result<TcpStream> {
    TcpStream::connect(addr).await
}
