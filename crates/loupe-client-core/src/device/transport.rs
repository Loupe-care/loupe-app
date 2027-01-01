//! Async byte-stream abstraction over Wi-Fi SoftAP TCP and USB-C Vendor Bulk.

use serde::{Deserialize, Serialize};

use crate::device::protocol::{PacketHeader, PacketType, LUP2_MAGIC, PKT_HEADER_LEN};
use crate::device::usb::{UsbReader, UsbTransport, UsbWriter};
use crate::device::wifi::{WifiReader, WifiTransport, WifiWriter};
use crate::error::LoupeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportKind {
    Wifi,
    Usb,
}

pub enum DeviceTransport {
    Wifi(WifiTransport),
    Usb(UsbTransport),
}

pub enum DeviceReader {
    Wifi(WifiReader),
    Usb(UsbReader),
}

pub enum DeviceWriter {
    Wifi(WifiWriter),
    Usb(UsbWriter),
}

impl DeviceTransport {
    pub fn kind(&self) -> TransportKind {
        match self {
            Self::Wifi(_) => TransportKind::Wifi,
            Self::Usb(_) => TransportKind::Usb,
        }
    }

    /// Split into independent reader and writer halves so a dedicated RX task can
    /// read `LUP2` frames uninterrupted without `tokio::select!` cancellation hazards.
    pub fn into_split(self) -> (DeviceReader, DeviceWriter) {
        match self {
            Self::Wifi(t) => {
                let (r, w) = t.into_split();
                (DeviceReader::Wifi(r), DeviceWriter::Wifi(w))
            }
            Self::Usb(t) => {
                let (r, w) = t.into_split();
                (DeviceReader::Usb(r), DeviceWriter::Usb(w))
            }
        }
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        match self {
            Self::Wifi(t) => t.write_all(data).await,
            Self::Usb(t) => t.write_all(data).await,
        }
    }

    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        match self {
            Self::Wifi(t) => t.read_exact(buf).await,
            Self::Usb(t) => t.read_exact(buf).await,
        }
    }

    pub async fn send_packet(
        &mut self,
        pkt_type: PacketType,
        seq: u16,
        payload: &[u8],
        with_crc: bool,
    ) -> Result<(), LoupeError> {
        let hdr = PacketHeader::new(pkt_type, seq, payload, with_crc);
        self.write_all(&hdr.encode()).await?;
        if !payload.is_empty() {
            self.write_all(payload).await?;
        }
        Ok(())
    }

    pub async fn recv_packet(&mut self) -> Result<(PacketHeader, Vec<u8>), LoupeError> {
        let mut raw_hdr = [0u8; PKT_HEADER_LEN];
        self.read_exact(&mut raw_hdr).await?;
        let hdr = PacketHeader::decode(&raw_hdr)?;
        let mut payload = vec![0u8; hdr.payload_len as usize];
        if !payload.is_empty() {
            self.read_exact(&mut payload).await?;
        }
        hdr.verify_payload_crc(&payload)?;
        Ok((hdr, payload))
    }

    /// Scan forward until a valid `LUP2` packet boundary is found, discarding any
    /// stale tail bytes left in a USB/TCP stream from an interrupted session.
    pub async fn recv_packet_resync(&mut self) -> Result<(PacketHeader, Vec<u8>), LoupeError> {
        const MAX_RESYNC_PAYLOAD_LEN: u32 = 8 * 1024 * 1024;
        let mut byte = [0u8; 1];

        loop {
            let mut win = [0u8; 4];
            loop {
                self.read_exact(&mut byte).await?;
                win.rotate_left(1);
                win[3] = byte[0];
                if win == LUP2_MAGIC {
                    break;
                }
            }

            let mut raw_hdr = [0u8; PKT_HEADER_LEN];
            raw_hdr[0..4].copy_from_slice(&LUP2_MAGIC);
            self.read_exact(&mut raw_hdr[4..PKT_HEADER_LEN]).await?;

            let hdr = match PacketHeader::decode(&raw_hdr) {
                Ok(h) if h.payload_len <= MAX_RESYNC_PAYLOAD_LEN => h,
                _ => continue,
            };

            let mut payload = vec![0u8; hdr.payload_len as usize];
            if !payload.is_empty() {
                self.read_exact(&mut payload).await?;
            }
            if hdr.verify_payload_crc(&payload).is_err() {
                continue;
            }
            return Ok((hdr, payload));
        }
    }
}

impl DeviceReader {
    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        match self {
            Self::Wifi(r) => r.read_exact(buf).await,
            Self::Usb(r) => r.read_exact(buf).await,
        }
    }

    pub async fn recv_packet(&mut self) -> Result<(PacketHeader, Vec<u8>), LoupeError> {
        let mut raw_hdr = [0u8; PKT_HEADER_LEN];
        self.read_exact(&mut raw_hdr).await?;
        let hdr = PacketHeader::decode(&raw_hdr)?;
        let mut payload = vec![0u8; hdr.payload_len as usize];
        if !payload.is_empty() {
            self.read_exact(&mut payload).await?;
        }
        hdr.verify_payload_crc(&payload)?;
        Ok((hdr, payload))
    }
}

impl DeviceWriter {
    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        match self {
            Self::Wifi(w) => w.write_all(data).await,
            Self::Usb(w) => w.write_all(data).await,
        }
    }

    pub async fn send_packet(
        &mut self,
        pkt_type: PacketType,
        seq: u16,
        payload: &[u8],
        with_crc: bool,
    ) -> Result<(), LoupeError> {
        let hdr = PacketHeader::new(pkt_type, seq, payload, with_crc);
        self.write_all(&hdr.encode()).await?;
        if !payload.is_empty() {
            self.write_all(payload).await?;
        }
        Ok(())
    }
}
