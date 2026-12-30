//! USB-C Vendor-Specific Bulk transport (Interface 2, `EP2 OUT 0x02` / `EP2 IN 0x82`).

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::collections::VecDeque;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use nusb::transfer::RequestBuffer;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use nusb::Interface;

use crate::error::LoupeError;

pub const LOUPE_USB_VID: u16 = 0x1209;
pub const LOUPE_USB_PID: u16 = 0xA17A;
pub const LOUPE_USB_VENDOR_IF: u8 = 2;
pub const LOUPE_USB_EP_OUT: u8 = 0x02;
pub const LOUPE_USB_EP_IN: u8 = 0x82;
/// Exact multiple of 512-byte USB HS bulk MPS to prevent macOS IOUSBHost overrun errors.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
const USB_READ_CHUNK: usize = 16 * 1024;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbTransport {
    iface: Interface,
    rx_buf: VecDeque<u8>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbReader {
    iface: Interface,
    rx_buf: VecDeque<u8>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbWriter {
    iface: Interface,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl UsbTransport {
    /// Find and claim the first connected Loupe composite device (`1209:A17A`, IF 2).
    pub fn open_first() -> Result<Self, LoupeError> {
        let info = nusb::list_devices()
            .map_err(|e| LoupeError::Transport(format!("USB enumeration failed: {e}")))?
            .find(|d| d.vendor_id() == LOUPE_USB_VID && d.product_id() == LOUPE_USB_PID)
            .ok_or_else(|| {
                LoupeError::DeviceNotFound(format!(
                    "USB ({:04X}:{:04X})",
                    LOUPE_USB_VID, LOUPE_USB_PID
                ))
            })?;

        let device = info
            .open()
            .map_err(|e| LoupeError::Transport(format!("USB open failed: {e}")))?;
        let iface = device
            .claim_interface(LOUPE_USB_VENDOR_IF)
            .map_err(|e| LoupeError::Transport(format!("USB claim IF 2 failed: {e}")))?;

        Ok(Self {
            iface,
            rx_buf: VecDeque::with_capacity(USB_READ_CHUNK),
        })
    }

    pub fn into_split(self) -> (UsbReader, UsbWriter) {
        let writer = UsbWriter {
            iface: self.iface.clone(),
        };
        let reader = UsbReader {
            iface: self.iface,
            rx_buf: self.rx_buf,
        };
        (reader, writer)
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        write_bulk_all(&self.iface, data).await
    }

    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        read_bulk_exact(&self.iface, &mut self.rx_buf, buf).await
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl UsbReader {
    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        read_bulk_exact(&self.iface, &mut self.rx_buf, buf).await
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl UsbWriter {
    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        write_bulk_all(&self.iface, data).await
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
async fn write_bulk_all(iface: &Interface, data: &[u8]) -> Result<(), LoupeError> {
    for chunk in data.chunks(USB_READ_CHUNK) {
        let completion = iface.bulk_out(LOUPE_USB_EP_OUT, chunk.to_vec()).await;
        completion
            .status
            .map_err(|e| LoupeError::Transport(format!("USB bulk OUT failed: {e}")))?;
    }
    Ok(())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
async fn read_bulk_exact(
    iface: &Interface,
    rx_buf: &mut VecDeque<u8>,
    buf: &mut [u8],
) -> Result<(), LoupeError> {
    let mut written = 0usize;
    while written < buf.len() {
        if !rx_buf.is_empty() {
            let need = buf.len() - written;
            let (s0, s1) = rx_buf.as_slices();
            let n0 = s0.len().min(need);
            buf[written..written + n0].copy_from_slice(&s0[..n0]);
            written += n0;
            let mut drained = n0;
            if written < buf.len() && !s1.is_empty() {
                let n1 = s1.len().min(buf.len() - written);
                buf[written..written + n1].copy_from_slice(&s1[..n1]);
                written += n1;
                drained += n1;
            }
            rx_buf.drain(..drained);
            if written == buf.len() {
                break;
            }
        }

        // Always request a full 16 KB MPS-aligned bulk IN transfer.
        let completion = iface
            .bulk_in(LOUPE_USB_EP_IN, RequestBuffer::new(USB_READ_CHUNK))
            .await;
        completion
            .status
            .map_err(|e| LoupeError::Transport(format!("USB bulk IN failed: {e}")))?;
        if completion.data.is_empty() {
            continue;
        }
        let take = completion.data.len().min(buf.len() - written);
        buf[written..written + take].copy_from_slice(&completion.data[..take]);
        written += take;
        if take < completion.data.len() {
            rx_buf.extend(&completion.data[take..]);
        }
    }
    Ok(())
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub struct UsbTransport;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub struct UsbReader;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub struct UsbWriter;

#[cfg(any(target_os = "ios", target_os = "android"))]
impl UsbTransport {
    pub fn open_first() -> Result<Self, LoupeError> {
        Err(LoupeError::Transport(
            "USB-C direct bulk transport is not supported on mobile; connect over Wi-Fi SoftAP"
                .into(),
        ))
    }

    pub fn into_split(self) -> (UsbReader, UsbWriter) {
        (UsbReader, UsbWriter)
    }

    pub async fn write_all(&mut self, _data: &[u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on mobile".into()))
    }

    pub async fn read_exact(&mut self, _buf: &mut [u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on mobile".into()))
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
impl UsbReader {
    pub async fn read_exact(&mut self, _buf: &mut [u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on mobile".into()))
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
impl UsbWriter {
    pub async fn write_all(&mut self, _data: &[u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on mobile".into()))
    }
}
