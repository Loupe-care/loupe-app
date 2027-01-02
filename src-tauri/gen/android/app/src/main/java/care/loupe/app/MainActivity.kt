package care.loupe.app

import android.annotation.SuppressLint
import android.os.Bundle
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    val contentView = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(contentView) { view, windowInsets ->
      val insets = windowInsets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime()
      )
      view.setPadding(insets.left, insets.top, insets.right, insets.bottom)
      WindowInsetsCompat.CONSUMED
    }

    // Start in Ceramic Porcelain light chrome to match the brand launch splash screen.
    applySystemBarTheme(isDark = false)

    // Register the Android USB-C Host bridge (LUP2 vendor bulk over Interface 2).
    LoupeUsbBridge.init(this)
  }

  override fun onDestroy() {
    if (isFinishing) {
      LoupeUsbBridge.shutdown()
    }
    super.onDestroy()
  }

  @SuppressLint("JavascriptInterface")
  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    webView.addJavascriptInterface(LoupeAndroidBridge(), "LoupeAndroid")
  }

  private fun applySystemBarTheme(isDark: Boolean) {
    val bgColor = ContextCompat.getColor(
      this,
      if (isDark) R.color.loupe_obsidian else R.color.loupe_porcelain
    )
    window.decorView.setBackgroundColor(bgColor)
    findViewById<View>(android.R.id.content)?.setBackgroundColor(bgColor)

    val controller = WindowCompat.getInsetsController(window, window.decorView)
    controller.isAppearanceLightStatusBars = !isDark
    controller.isAppearanceLightNavigationBars = !isDark
  }

  inner class LoupeAndroidBridge {
    @JavascriptInterface
    fun setSystemBarTheme(isDark: Boolean) {
      runOnUiThread {
        applySystemBarTheme(isDark)
      }
    }
  }
}
