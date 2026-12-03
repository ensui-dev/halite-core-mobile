package dev.ensui.halite.proto.tauri

import android.os.Bundle

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // No enableEdgeToEdge(): WebView 113 (the test device) reports no safe-area insets to
    // the page, so the header would sit under the status bar. Android 15+ forces
    // edge-to-edge; then insets must come from the native side (M1).
    super.onCreate(savedInstanceState)
  }
}
