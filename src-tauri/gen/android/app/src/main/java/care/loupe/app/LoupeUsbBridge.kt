package care.loupe.app

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import android.os.Build
import android.util.Log
import androidx.annotation.Keep
import androidx.core.content.ContextCompat
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Kotlin side of the Android USB-C Host bridge for Loupe `LUP2` vendor bulk transfers.
 *
 * Rust calls `openDevice`, `bulkRead`, `bulkWrite`, and `closeSession` via JNI after
 * `init()` registers this singleton with `nativeRegister()`.
 */
@Keep
object LoupeUsbBridge {
  private const val TAG = "LoupeUsbBridge"
  private const val MAX_BULK_CHUNK = 16 * 1024

  const val ERR_NOT_FOUND = -1L
  const val ERR_PERMISSION_DENIED = -2L
  const val ERR_PERMISSION_TIMEOUT = -3L
  const val ERR_OPEN_FAILED = -4L
  const val ERR_UNSUPPORTED = -5L

  const val IO_ERROR_DISCONNECTED = -2

  private class UsbSession(
    val handle: Long,
    val deviceId: Int,
    val connection: UsbDeviceConnection,
    val iface: UsbInterface,
    val epOut: UsbEndpoint,
    val epIn: UsbEndpoint,
  ) {
    val closed = AtomicBoolean(false)
    val detached = AtomicBoolean(false)

    fun close() {
      if (!closed.compareAndSet(false, true)) return
      try {
        connection.releaseInterface(iface)
      } catch (e: Throwable) {
        Log.w(TAG, "releaseInterface failed for handle=$handle", e)
      }
      try {
        connection.close()
      } catch (e: Throwable) {
        Log.w(TAG, "connection.close failed for handle=$handle", e)
      }
    }
  }

  private val initialized = AtomicBoolean(false)
  private val nativeRegistered = AtomicBoolean(false)
  private val detachReceiverRegistered = AtomicBoolean(false)
  private val nextHandle = AtomicLong(1L)
  private val openLock = Any()
  private val sessions = ConcurrentHashMap<Long, UsbSession>()

  @Volatile
  private var appContext: Context? = null

  @Volatile
  private var usbManager: UsbManager? = null

  private val detachReceiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context?, intent: Intent?) {
      if (intent?.action != UsbManager.ACTION_USB_DEVICE_DETACHED) return
      val device = extractUsbDevice(intent) ?: return
      val detachedId = device.deviceId
      val iterator = sessions.entries.iterator()
      while (iterator.hasNext()) {
        val entry = iterator.next()
        if (entry.value.deviceId == detachedId) {
          entry.value.detached.set(true)
          entry.value.close()
          iterator.remove()
          Log.i(TAG, "USB device detached (deviceId=$detachedId, handle=${entry.key})")
        }
      }
    }
  }

  @JvmStatic
  private external fun nativeRegister(bridge: LoupeUsbBridge)

  fun init(context: Context) {
    val appCtx = context.applicationContext
    appContext = appCtx
    usbManager = appCtx.getSystemService(Context.USB_SERVICE) as? UsbManager

    if (detachReceiverRegistered.compareAndSet(false, true)) {
      val filter = IntentFilter(UsbManager.ACTION_USB_DEVICE_DETACHED)
      ContextCompat.registerReceiver(
        appCtx,
        detachReceiver,
        filter,
        ContextCompat.RECEIVER_NOT_EXPORTED,
      )
    }

    if (initialized.compareAndSet(false, true) && nativeRegistered.compareAndSet(false, true)) {
      try {
        nativeRegister(this)
      } catch (e: UnsatisfiedLinkError) {
        nativeRegistered.set(false)
        initialized.set(false)
        Log.e(TAG, "Failed to register LoupeUsbBridge with native library", e)
      }
    }
  }

  fun shutdown() {
    for (entry in sessions.values) {
      entry.close()
    }
    sessions.clear()

    val ctx = appContext
    if (ctx != null && detachReceiverRegistered.compareAndSet(true, false)) {
      try {
        ctx.unregisterReceiver(detachReceiver)
      } catch (_: IllegalArgumentException) {
        // Already unregistered.
      }
    }
  }

  @Keep
  fun openDevice(
    vid: Int,
    pid: Int,
    interfaceNumber: Int,
    epOutAddr: Int,
    epInAddr: Int,
    permissionTimeoutMs: Int,
  ): Long = synchronized(openLock) {
    val ctx = appContext ?: return ERR_UNSUPPORTED
    val manager = usbManager ?: return ERR_UNSUPPORTED

    if (!ctx.packageManager.hasSystemFeature(PackageManager.FEATURE_USB_HOST)) {
      return ERR_UNSUPPORTED
    }

    val device = manager.deviceList.values.firstOrNull {
      it.vendorId == vid && it.productId == pid
    } ?: return ERR_NOT_FOUND

    if (!manager.hasPermission(device)) {
      val permResult = requestPermissionBlocking(ctx, manager, device, permissionTimeoutMs)
      if (permResult != 0L) {
        return permResult
      }
    }

    val iface = findInterface(device, interfaceNumber) ?: run {
      Log.w(TAG, "USB interface $interfaceNumber not found on ${device.deviceName}")
      return ERR_OPEN_FAILED
    }

    val epOut = findBulkEndpoint(iface, epOutAddr, UsbConstants.USB_DIR_OUT) ?: run {
      Log.w(TAG, "USB bulk OUT endpoint 0x${epOutAddr.toString(16)} not found on IF $interfaceNumber")
      return ERR_OPEN_FAILED
    }

    val epIn = findBulkEndpoint(iface, epInAddr, UsbConstants.USB_DIR_IN) ?: run {
      Log.w(TAG, "USB bulk IN endpoint 0x${epInAddr.toString(16)} not found on IF $interfaceNumber")
      return ERR_OPEN_FAILED
    }

    val connection = manager.openDevice(device) ?: run {
      Log.w(TAG, "UsbManager.openDevice returned null for ${device.deviceName}")
      return ERR_OPEN_FAILED
    }

    if (!connection.claimInterface(iface, true)) {
      Log.w(TAG, "claimInterface($interfaceNumber, force=true) failed for ${device.deviceName}")
      connection.close()
      return ERR_OPEN_FAILED
    }

    val handle = nextHandle.getAndIncrement()
    sessions[handle] = UsbSession(
      handle = handle,
      deviceId = device.deviceId,
      connection = connection,
      iface = iface,
      epOut = epOut,
      epIn = epIn,
    )
    Log.i(TAG, "Opened USB session handle=$handle (${device.deviceName}, IF $interfaceNumber)")
    return handle
  }

  /**
   * Read up to `maxLen` bytes from bulk IN into `dst[0..maxLen)`.
   *
   * Returns:
   *  - `> 0`: number of bytes read
   *  - `0`: idle timeout / zero-length packet (caller should retry if still open)
   *  - `-2` (`IO_ERROR_DISCONNECTED`): detached, closed, or invalid handle
   */
  @Keep
  fun bulkRead(handle: Long, dst: ByteArray, maxLen: Int, timeoutMs: Int): Int {
    val session = sessions[handle] ?: return IO_ERROR_DISCONNECTED
    if (session.closed.get() || session.detached.get()) return IO_ERROR_DISCONNECTED

    val len = maxLen.coerceIn(0, dst.size)
    if (len == 0) return 0

    val n = session.connection.bulkTransfer(session.epIn, dst, 0, len, timeoutMs)
    if (n >= 0) {
      return n
    }

    if (session.closed.get() || session.detached.get() || !isDeviceAttached(session.deviceId)) {
      closeSession(handle)
      return IO_ERROR_DISCONNECTED
    }

    // Timeout while device is still attached.
    return 0
  }

  /**
   * Write `length` bytes from `src[0..length)` to bulk OUT in 16 KB chunks.
   *
   * Returns total bytes written, or `-2` (`IO_ERROR_DISCONNECTED`) on failure/detach.
   */
  @Keep
  fun bulkWrite(handle: Long, src: ByteArray, length: Int, timeoutMs: Int): Int {
    val session = sessions[handle] ?: return IO_ERROR_DISCONNECTED
    if (session.closed.get() || session.detached.get()) return IO_ERROR_DISCONNECTED

    val total = length.coerceIn(0, src.size)
    var written = 0
    while (written < total) {
      if (session.closed.get() || session.detached.get()) {
        return IO_ERROR_DISCONNECTED
      }
      val chunk = minOf(MAX_BULK_CHUNK, total - written)
      val n = session.connection.bulkTransfer(session.epOut, src, written, chunk, timeoutMs)
      if (n < 0) {
        if (session.closed.get() || session.detached.get() || !isDeviceAttached(session.deviceId)) {
          closeSession(handle)
        }
        return IO_ERROR_DISCONNECTED
      }
      written += n
      if (n == 0 && chunk > 0) {
        return IO_ERROR_DISCONNECTED
      }
    }
    return written
  }

  @Keep
  fun closeSession(handle: Long) {
    val session = sessions.remove(handle) ?: return
    session.close()
  }

  private fun isDeviceAttached(deviceId: Int): Boolean {
    val manager = usbManager ?: return false
    return manager.deviceList.values.any { it.deviceId == deviceId }
  }

  private fun findInterface(device: UsbDevice, interfaceNumber: Int): UsbInterface? {
    for (i in 0 until device.interfaceCount) {
      val iface = device.getInterface(i)
      if (iface.id == interfaceNumber) return iface
    }
    return null
  }

  private fun findBulkEndpoint(iface: UsbInterface, address: Int, direction: Int): UsbEndpoint? {
    for (i in 0 until iface.endpointCount) {
      val ep = iface.getEndpoint(i)
      if (
        ep.type == UsbConstants.USB_ENDPOINT_XFER_BULK &&
        ep.direction == direction &&
        ep.address == address
      ) {
        return ep
      }
    }
    return null
  }

  private fun requestPermissionBlocking(
    ctx: Context,
    manager: UsbManager,
    device: UsbDevice,
    timeoutMs: Int,
  ): Long {
    val action = "${ctx.packageName}.USB_PERMISSION"
    val latch = CountDownLatch(1)
    val granted = AtomicBoolean(false)

    val receiver = object : BroadcastReceiver() {
      override fun onReceive(context: Context?, intent: Intent?) {
        if (intent?.action != action) return
        val receivedDevice = extractUsbDevice(intent)
        if (receivedDevice != null && receivedDevice.deviceId != device.deviceId) return
        val ok = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
        granted.set(ok)
        latch.countDown()
      }
    }

    val filter = IntentFilter(action)
    ContextCompat.registerReceiver(
      ctx,
      receiver,
      filter,
      ContextCompat.RECEIVER_NOT_EXPORTED,
    )

    try {
      // Explicit intent with package name satisfies Android 14+ FLAG_MUTABLE PendingIntent rules.
      val permIntent = Intent(action).apply {
        setPackage(ctx.packageName)
      }
      val flags = PendingIntent.FLAG_UPDATE_CURRENT or
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
      val pendingIntent = PendingIntent.getBroadcast(ctx, 0, permIntent, flags)
      manager.requestPermission(device, pendingIntent)

      val completed = latch.await(timeoutMs.toLong().coerceAtLeast(1000L), TimeUnit.MILLISECONDS)
      if (granted.get() || manager.hasPermission(device)) {
        return 0L
      }
      return if (completed) ERR_PERMISSION_DENIED else ERR_PERMISSION_TIMEOUT
    } catch (e: InterruptedException) {
      Thread.currentThread().interrupt()
      return ERR_PERMISSION_TIMEOUT
    } finally {
      try {
        ctx.unregisterReceiver(receiver)
      } catch (_: IllegalArgumentException) {
        // Already unregistered.
      }
    }
  }

  private fun extractUsbDevice(intent: Intent): UsbDevice? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
    } else {
      @Suppress("DEPRECATION")
      intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
    }
}
