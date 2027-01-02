//! USB-C Vendor-Specific Bulk transport (Interface 0, `EP2 OUT 0x02` / `EP2 IN 0x82`).

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::collections::VecDeque;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
use nusb::transfer::{Queue, RequestBuffer};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use nusb::Interface;

#[cfg(not(target_os = "android"))]
use crate::error::LoupeError;

pub const LOUPE_USB_VID: u16 = 0x1209;
pub const LOUPE_USB_PID: u16 = 0xA17A;
pub const LOUPE_USB_VENDOR_IF: u8 = 0;
pub const LOUPE_USB_EP_OUT: u8 = 0x02;
pub const LOUPE_USB_EP_IN: u8 = 0x82;
/// Exact multiple of 512-byte USB HS bulk MPS (matches firmware VND_TX_MAX_XFER = 64 KB)
/// to minimize macOS IOUSBHost kernel round-trips per frame.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
const USB_READ_CHUNK: usize = 64 * 1024;
/// Number of concurrent Bulk IN URBs kept in flight to saturate USB 2.0 HS microframes.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
const USB_IN_FLIGHT: usize = 4;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbTransport {
    iface: Interface,
    rx_queue: Queue<RequestBuffer>,
    rx_buf: VecDeque<u8>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbReader {
    rx_queue: Queue<RequestBuffer>,
    rx_buf: VecDeque<u8>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct UsbWriter {
    iface: Interface,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl UsbTransport {
    /// Find and claim the first connected Loupe Vendor Bulk device (`1209:A17A`, IF 0).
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
            .map_err(|e| LoupeError::Transport(format!("USB claim IF 0 failed: {e}")))?;

        let rx_queue = iface.bulk_in_queue(LOUPE_USB_EP_IN);

        Ok(Self {
            iface,
            rx_queue,
            rx_buf: VecDeque::with_capacity(USB_READ_CHUNK * 2),
        })
    }

    pub async fn open_first_async() -> Result<Self, LoupeError> {
        Self::open_first()
    }

    pub fn into_split(self) -> (UsbReader, UsbWriter) {
        let writer = UsbWriter {
            iface: self.iface,
        };
        let reader = UsbReader {
            rx_queue: self.rx_queue,
            rx_buf: self.rx_buf,
        };
        (reader, writer)
    }

    pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
        write_bulk_all(&self.iface, data).await
    }

    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        read_bulk_exact(&mut self.rx_queue, &mut self.rx_buf, buf).await
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl UsbReader {
    pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
        read_bulk_exact(&mut self.rx_queue, &mut self.rx_buf, buf).await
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
    rx_queue: &mut Queue<RequestBuffer>,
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

        // Keep USB_IN_FLIGHT concurrent 64 KB Bulk IN transfers queued at all times.
        while rx_queue.pending() < USB_IN_FLIGHT {
            rx_queue.submit(RequestBuffer::new(USB_READ_CHUNK));
        }

        let completion = rx_queue.next_complete().await;
        let status = completion.status;
        let data = completion.data;
        if let Err(e) = status {
            rx_queue.cancel_all();
            return Err(LoupeError::Transport(format!("USB bulk IN failed: {e}")));
        }
        if !data.is_empty() {
            let take = data.len().min(buf.len() - written);
            buf[written..written + take].copy_from_slice(&data[..take]);
            written += take;
            if take < data.len() {
                rx_buf.extend(&data[take..]);
            }
        }
        // Recycle the completed buffer immediately to avoid per-transfer heap allocations.
        rx_queue.submit(RequestBuffer::reuse(data, USB_READ_CHUNK));
    }
    Ok(())
}

#[cfg(target_os = "android")]
mod android {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};

    use jni::objects::{GlobalRef, JByteArray, JObject, JValue};
    use jni::{JNIEnv, JavaVM};

    use super::{LOUPE_USB_EP_IN, LOUPE_USB_EP_OUT, LOUPE_USB_PID, LOUPE_USB_VENDOR_IF, LOUPE_USB_VID};
    use crate::error::LoupeError;

    const USB_READ_CHUNK: usize = 16 * 1024;
    const USB_PERMISSION_TIMEOUT_MS: i32 = 30_000;
    const USB_READ_TIMEOUT_MS: i32 = 500;
    const USB_WRITE_TIMEOUT_MS: i32 = 2_000;

    const ERR_NOT_FOUND: i64 = -1;
    const ERR_PERMISSION_DENIED: i64 = -2;
    const ERR_PERMISSION_TIMEOUT: i64 = -3;
    const ERR_OPEN_FAILED: i64 = -4;
    const ERR_UNSUPPORTED: i64 = -5;

    const IO_ERROR_DISCONNECTED: i32 = -2;

    struct AndroidUsbBridge {
        vm: JavaVM,
        bridge: GlobalRef,
    }

    static BRIDGE: OnceLock<AndroidUsbBridge> = OnceLock::new();

    /// Register the Kotlin `LoupeUsbBridge` singleton from `JNI` (`nativeRegister`).
    pub fn init_android_usb_bridge(
        env: &JNIEnv<'_>,
        bridge: &JObject<'_>,
    ) -> Result<(), LoupeError> {
        if BRIDGE.get().is_some() {
            return Ok(());
        }
        let vm = env
            .get_java_vm()
            .map_err(|e| LoupeError::Transport(format!("JNI get_java_vm failed: {e}")))?;
        let global = env
            .new_global_ref(bridge)
            .map_err(|e| LoupeError::Transport(format!("JNI new_global_ref failed: {e}")))?;
        let _ = BRIDGE.set(AndroidUsbBridge { vm, bridge: global });
        Ok(())
    }

    fn get_bridge() -> Result<&'static AndroidUsbBridge, LoupeError> {
        BRIDGE.get().ok_or_else(|| {
            LoupeError::Transport(
                "Android USB bridge is not initialized; restart the app and try again".into(),
            )
        })
    }

    fn map_jni_err(context: &str, err: jni::errors::Error) -> LoupeError {
        LoupeError::Transport(format!("Android USB {context} failed: {err}"))
    }

    fn clear_exception_if_any(env: &mut JNIEnv<'_>) {
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
    }

    fn close_handle_blocking(handle: i64) {
        let Some(b) = BRIDGE.get() else {
            return;
        };
        if let Ok(mut env) = b.vm.attach_current_thread() {
            let _ = env.call_method(
                b.bridge.as_obj(),
                "closeSession",
                "(J)V",
                &[JValue::Long(handle)],
            );
            clear_exception_if_any(&mut env);
        }
    }

    struct AndroidUsbSession {
        handle: i64,
        closed: AtomicBool,
    }

    impl AndroidUsbSession {
        fn close(&self) {
            if !self.closed.swap(true, Ordering::AcqRel) {
                close_handle_blocking(self.handle);
            }
        }
    }

    impl Drop for AndroidUsbSession {
        fn drop(&mut self) {
            self.close();
        }
    }

    pub struct UsbTransport {
        session: Arc<AndroidUsbSession>,
        rx_buf: VecDeque<u8>,
    }

    pub struct UsbReader {
        session: Arc<AndroidUsbSession>,
        rx_buf: VecDeque<u8>,
    }

    pub struct UsbWriter {
        session: Arc<AndroidUsbSession>,
    }

    fn open_device_blocking() -> Result<Arc<AndroidUsbSession>, LoupeError> {
        let b = get_bridge()?;
        let mut env = b
            .vm
            .attach_current_thread()
            .map_err(|e| map_jni_err("attach thread", e))?;

        let result = env
            .call_method(
                b.bridge.as_obj(),
                "openDevice",
                "(IIIIII)J",
                &[
                    JValue::Int(LOUPE_USB_VID as i32),
                    JValue::Int(LOUPE_USB_PID as i32),
                    JValue::Int(LOUPE_USB_VENDOR_IF as i32),
                    JValue::Int(LOUPE_USB_EP_OUT as i32),
                    JValue::Int(LOUPE_USB_EP_IN as i32),
                    JValue::Int(USB_PERMISSION_TIMEOUT_MS),
                ],
            )
            .and_then(|v| v.j());

        clear_exception_if_any(&mut env);
        let handle = result.map_err(|e| map_jni_err("openDevice", e))?;

        match handle {
            h if h > 0 => Ok(Arc::new(AndroidUsbSession {
                handle: h,
                closed: AtomicBool::new(false),
            })),
            ERR_NOT_FOUND => Err(LoupeError::DeviceNotFound(format!(
                "USB ({:04X}:{:04X})",
                LOUPE_USB_VID, LOUPE_USB_PID
            ))),
            ERR_PERMISSION_DENIED => Err(LoupeError::Transport(
                "USB permission denied by user".into(),
            )),
            ERR_PERMISSION_TIMEOUT => Err(LoupeError::Transport(
                "USB permission request timed out".into(),
            )),
            ERR_UNSUPPORTED => Err(LoupeError::Transport(
                "Android USB Host mode is not supported on this device".into(),
            )),
            ERR_OPEN_FAILED | _ => Err(LoupeError::Transport(format!(
                "Failed to open Loupe USB device (IF {LOUPE_USB_VENDOR_IF})"
            ))),
        }
    }

    fn write_bulk_blocking(session: &AndroidUsbSession, data: &[u8]) -> Result<(), LoupeError> {
        if session.closed.load(Ordering::Acquire) {
            return Err(LoupeError::Transport("USB session closed".into()));
        }
        let b = get_bridge()?;
        let mut env = b
            .vm
            .attach_current_thread()
            .map_err(|e| map_jni_err("attach thread", e))?;

        let jbuf = env
            .byte_array_from_slice(data)
            .map_err(|e| map_jni_err("allocate write buffer", e))?;
        let obj: JObject<'_> = jbuf.into();

        let written = env
            .call_method(
                b.bridge.as_obj(),
                "bulkWrite",
                "(J[BII)I",
                &[
                    JValue::Long(session.handle),
                    JValue::Object(&obj),
                    JValue::Int(data.len() as i32),
                    JValue::Int(USB_WRITE_TIMEOUT_MS),
                ],
            )
            .and_then(|v| v.i());

        clear_exception_if_any(&mut env);
        let written = written.map_err(|e| map_jni_err("bulkWrite", e))?;
        if written == IO_ERROR_DISCONNECTED || written < 0 || (written as usize) != data.len() {
            session.close();
            return Err(LoupeError::Transport("USB bulk OUT failed or device detached".into()));
        }
        Ok(())
    }

    fn read_bulk_chunks_blocking(
        session: &AndroidUsbSession,
        need: usize,
    ) -> Result<Vec<u8>, LoupeError> {
        let b = get_bridge()?;
        let mut env = b
            .vm
            .attach_current_thread()
            .map_err(|e| map_jni_err("attach thread", e))?;

        let jbuf: JByteArray<'_> = env
            .new_byte_array(USB_READ_CHUNK as i32)
            .map_err(|e| map_jni_err("allocate read buffer", e))?;
        let mut out = Vec::with_capacity(need);
        let mut scratch = vec![0i8; USB_READ_CHUNK];

        while out.len() < need {
            if session.closed.load(Ordering::Acquire) {
                return Err(LoupeError::Transport("USB session closed".into()));
            }

            let n = env
                .call_method(
                    b.bridge.as_obj(),
                    "bulkRead",
                    "(J[BII)I",
                    &[
                        JValue::Long(session.handle),
                        JValue::Object(jbuf.as_ref()),
                        JValue::Int(USB_READ_CHUNK as i32),
                        JValue::Int(USB_READ_TIMEOUT_MS),
                    ],
                )
                .and_then(|v| v.i());

            clear_exception_if_any(&mut env);
            let n = n.map_err(|e| map_jni_err("bulkRead", e))?;
            if n == IO_ERROR_DISCONNECTED || n < 0 {
                session.close();
                return Err(LoupeError::Transport("USB bulk IN failed or device detached".into()));
            }
            if n == 0 {
                continue;
            }
            let n = (n as usize).min(USB_READ_CHUNK);
            env.get_byte_array_region(&jbuf, 0, &mut scratch[..n])
                .map_err(|e| map_jni_err("copy read buffer", e))?;
            // SAFETY: i8 and u8 have identical size and alignment.
            let bytes = unsafe { std::slice::from_raw_parts(scratch.as_ptr() as *const u8, n) };
            out.extend_from_slice(bytes);
        }

        Ok(out)
    }

    async fn write_bulk_all(session: &Arc<AndroidUsbSession>, data: &[u8]) -> Result<(), LoupeError> {
        let session = Arc::clone(session);
        let payload = data.to_vec();
        tokio::task::spawn_blocking(move || write_bulk_blocking(&session, &payload))
            .await
            .map_err(|e| LoupeError::Transport(format!("USB write task failed: {e}")))?
    }

    async fn read_bulk_exact(
        session: &Arc<AndroidUsbSession>,
        rx_buf: &mut VecDeque<u8>,
        buf: &mut [u8],
    ) -> Result<(), LoupeError> {
        let mut written = 0usize;
        if !rx_buf.is_empty() {
            let need = buf.len();
            let (s0, s1) = rx_buf.as_slices();
            let n0 = s0.len().min(need);
            buf[..n0].copy_from_slice(&s0[..n0]);
            written += n0;
            let mut drained = n0;
            if written < buf.len() && !s1.is_empty() {
                let n1 = s1.len().min(buf.len() - written);
                buf[written..written + n1].copy_from_slice(&s1[..n1]);
                written += n1;
                drained += n1;
            }
            rx_buf.drain(..drained);
        }

        if written == buf.len() {
            return Ok(());
        }

        let need = buf.len() - written;
        let session = Arc::clone(session);
        let chunk = tokio::task::spawn_blocking(move || read_bulk_chunks_blocking(&session, need))
            .await
            .map_err(|e| LoupeError::Transport(format!("USB read task failed: {e}")))??;

        let take = chunk.len().min(need);
        buf[written..written + take].copy_from_slice(&chunk[..take]);
        if take < chunk.len() {
            rx_buf.extend(&chunk[take..]);
        }
        Ok(())
    }

    impl UsbTransport {
        pub fn open_first() -> Result<Self, LoupeError> {
            let session = open_device_blocking()?;
            Ok(Self {
                session,
                rx_buf: VecDeque::with_capacity(USB_READ_CHUNK),
            })
        }

        pub async fn open_first_async() -> Result<Self, LoupeError> {
            let session = tokio::task::spawn_blocking(open_device_blocking)
                .await
                .map_err(|e| LoupeError::Transport(format!("USB open task failed: {e}")))??;
            Ok(Self {
                session,
                rx_buf: VecDeque::with_capacity(USB_READ_CHUNK),
            })
        }

        pub fn into_split(self) -> (UsbReader, UsbWriter) {
            let writer = UsbWriter {
                session: Arc::clone(&self.session),
            };
            let reader = UsbReader {
                session: self.session,
                rx_buf: self.rx_buf,
            };
            (reader, writer)
        }

        pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
            write_bulk_all(&self.session, data).await
        }

        pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
            read_bulk_exact(&self.session, &mut self.rx_buf, buf).await
        }
    }

    impl UsbReader {
        pub async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), LoupeError> {
            read_bulk_exact(&self.session, &mut self.rx_buf, buf).await
        }
    }

    impl UsbWriter {
        pub async fn write_all(&mut self, data: &[u8]) -> Result<(), LoupeError> {
            write_bulk_all(&self.session, data).await
        }
    }
}

#[cfg(target_os = "android")]
pub use android::{init_android_usb_bridge, UsbReader, UsbTransport, UsbWriter};

#[cfg(target_os = "ios")]
pub struct UsbTransport;

#[cfg(target_os = "ios")]
pub struct UsbReader;

#[cfg(target_os = "ios")]
pub struct UsbWriter;

#[cfg(target_os = "ios")]
impl UsbTransport {
    pub fn open_first() -> Result<Self, LoupeError> {
        Err(LoupeError::Transport(
            "USB-C direct bulk transport is not supported on iOS/iPadOS; connect over Wi-Fi SoftAP"
                .into(),
        ))
    }

    pub async fn open_first_async() -> Result<Self, LoupeError> {
        Self::open_first()
    }

    pub fn into_split(self) -> (UsbReader, UsbWriter) {
        (UsbReader, UsbWriter)
    }

    pub async fn write_all(&mut self, _data: &[u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on iOS/iPadOS".into()))
    }

    pub async fn read_exact(&mut self, _buf: &mut [u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on iOS/iPadOS".into()))
    }
}

#[cfg(target_os = "ios")]
impl UsbReader {
    pub async fn read_exact(&mut self, _buf: &mut [u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on iOS/iPadOS".into()))
    }
}

#[cfg(target_os = "ios")]
impl UsbWriter {
    pub async fn write_all(&mut self, _data: &[u8]) -> Result<(), LoupeError> {
        Err(LoupeError::Transport("USB transport unavailable on iOS/iPadOS".into()))
    }
}
