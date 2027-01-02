# loupe-app

Cross-platform Desktop (**macOS, Windows, Linux**) and Mobile (**iOS 15+, Android API 26+**) client for **Loupe** (`care.loupe.app`).

Built with **Tauri v2**, a lightweight **TypeScript + Vite** frontend, and the shared headless Rust crate [`crates/loupe-client-core`](crates/loupe-client-core) (`AGPL-3.0`).

---

## Key Features

- **Dual-Transport `LUP2` Device Session:** Connects directly to a Loupe device over either **Wi-Fi 6 SoftAP** (`TCP :5050`) or **USB-C High-Speed Vendor Bulk** (`1209:A17A`, Interface 2) via `loupe-client-core`.
- **Real-Time 4×4 RGB-IR Demosaicing:** Supports both a **WebGL2 GPU shader** (`src/demosaic.ts`) and pure-Rust CPU demosaicing (`crates/loupe-client-core/src/demosaic.rs`) for Strategy B raw CFA preview streams (`LPFR` binary IPC channel).
- **Live Scan UI:** Guided capture workflow with real-time device telemetry, ToF / skin-seal gating, preview resolution/lighting controls, and the **Warm Precision** theme.
- **Offline `.loupe` Verification & Calibration Parsing:** Verifies Ed25519 Factory CA certificate chains, ECDSA P-256 device signatures, SHA-256 frame digests, and `LCAL` v1 CRC32/SHA-256 calibration blobs locally without network access.
- **Bitwarden-Style Custom Server URL:** Points to `https://cloud.loupe.care` by default (`DEFAULT_SERVER_URL`) and supports discovering/switching to any self-hosted [`loupe-server`](https://github.com/Loupe-care/loupe-server) instance.

---

## Architecture & Directory Layout

```text
loupe-app/
├── index.html                        # App shell entry
├── package.json                      # Frontend scripts (dev, typecheck, build, preview)
├── vite.config.ts                    # Vite bundler configuration
├── public/                           # Web icons (favicon.svg, apple-touch-icon.png)
├── scripts/
│   └── generate_brand_assets.py      # Generates app icons & splash screens
├── src/                              # TypeScript + WebGL2 frontend
│   ├── main.ts                       # Application state & UI views
│   ├── bridge.ts                     # Typed Tauri IPC bridge
│   ├── demosaic.ts                   # WebGL2 Strategy B 4×4 RGB-IR shader
│   ├── types.ts                      # Shared TypeScript interfaces
│   └── styles.css                    # Warm Precision design system styles
├── src-tauri/                        # Tauri v2 native shell
│   ├── Cargo.toml
│   ├── tauri.conf.json               # Bundle metadata, CSP, iOS/Android targets
│   ├── capabilities/                 # Tauri v2 permissions
│   ├── icons/ & splash/              # Desktop, iOS & Android assets
│   └── src/
│       ├── lib.rs                    # IPC commands & DeviceManager state
│       └── main.rs                   # Desktop entry point
└── crates/
    └── loupe-client-core/            # Shared headless Rust core (zero UI deps)
        ├── Cargo.toml                # AGPL-3.0-only
        ├── src/
        │   ├── archive.rs            # .loupe archive reader & verifier
        │   ├── client.rs             # LoupeServerClient HTTP client
        │   ├── crypto.rs             # Ed25519 + ECDSA P-256 + SHA-256 helpers
        │   ├── demosaic.rs           # Pure-Rust VD16GZ 4×4 RGB-IR demosaic
        │   ├── device/               # Dual-transport LUP2 protocol (USB-C / Wi-Fi)
        │   ├── error.rs              # Shared error types
        │   ├── lcal.rs               # LCAL v1 binary calibration parser
        │   └── lib.rs                # Public crate exports
        └── tests/                    # Integration tests (archive, demosaic, protocol)
```

---

## Tauri IPC Commands

Exposed in `src-tauri/src/lib.rs`:

| Command | Description |
| :--- | :--- |
| `connect_device` | Open a `LUP2` session over USB-C or Wi-Fi (`mode`, optional `wifi_addr`, `demosaic_in_rust`) and stream preview frames. |
| `disconnect_device` | Gracefully close the active device session. |
| `set_device_config` | Update preview resolution, FPS, JPEG quality, or illumination mode. |
| `trigger_burst_capture` | Capture a multi-frame RAW10 burst with optional `require_skin_seal` gating. |
| `discover_server` | Query `/api/v1/capabilities` on a custom or default `loupe-server` URL. |
| `verify_loupe_archive` | Verify a `.loupe` archive on disk offline (with optional `ca_pubkey_hex` override). |
| `list_local_captures` | Enumerate and inspect local `.loupe` archives in a directory. |
| `demosaic_preview_jpeg` | Decode/demosaic a raw CFA or color preview JPEG via `loupe-client-core`. |

---

## Prerequisites

- **Node.js** 18+ and `npm`
- **Rust** stable toolchain (`rustup`)
- Platform build dependencies for [Tauri v2](https://v2.tauri.app/start/prerequisites/) (Xcode Command Line Tools on macOS, WebKitGTK on Linux, MSVC/WebView2 on Windows)

---

## Development & Testing

### Frontend

```bash
npm install
npm run dev         # Start Vite dev server on http://localhost:5173
npm run typecheck   # TypeScript type check (`tsc --noEmit`)
npm run build       # Type check + production bundle to dist/
```

### Shared Rust Core (`loupe-client-core`)

```bash
cd crates/loupe-client-core
cargo test
```

### Tauri Shell

```bash
cd src-tauri
cargo check
```

To run the full Desktop app using the Tauri CLI:

```bash
npx tauri dev
```

*(Install `@tauri-apps/cli` locally or globally if not already available, or use `cargo install tauri-cli`.)*

### Android Build & Publishing (Google Play)

Set the Android toolchain environment variables in your shell:

```bash
export JAVA_HOME="/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
export ANDROID_HOME="$HOME/Library/Android/sdk"
export NDK_HOME="$HOME/Library/Android/sdk/ndk/28.2.13676358"
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$HOME/.local/bin:$PATH"
```

Run a debug APK build:

```bash
npx tauri android build --debug --apk --target aarch64
```

When ready to publish a signed release App Bundle (`.aab`) for Google Play (`care.loupe.app`):

```bash
# 1. Generate an upload keystore (keep it backed up outside git)
keytool -genkey -v -keystore /path/to/loupe-upload.jks \
  -keyalg RSA -keysize 2048 -validity 10000 -alias loupe-upload

# 2. Copy and fill in the gitignored signing config
cp src-tauri/gen/android/keystore.properties.example \
   src-tauri/gen/android/keystore.properties

# 3. Build the signed release App Bundle (.aab)
npx tauri android build --aab
```

Output bundle: `src-tauri/gen/android/app/build/outputs/bundle/universalRelease/app-universal-release.aab`

> **Reminders:**
> - Never commit `keystore.properties` or any `*.jks` / `*.keystore` file to git.
> - Bump `versionCode` / `versionName` on every new Play Console upload.
> - Personal Play Console accounts created after Nov 13, 2023 require ≥ 12 opted-in testers on a **Closed Testing** track for 14 consecutive days before Production access (Organization accounts with a D-U-N-S number are exempt).

---

## Related Repositories

| Repository | Description |
| :--- | :--- |
| [`Loupe-care/loupe-core`](https://github.com/Loupe-care/loupe-core) | Open-source linear 4×4 RGB-IR imaging pipeline & worker |
| [`Loupe-care/loupe-server`](https://github.com/Loupe-care/loupe-server) | Open-source self-hostable FastAPI backend + Docker Compose stack |
| [loupe.care](https://loupe.care) | Product overview, documentation, and downloads |

## License & Trademarks

Licensed under the **GNU Affero General Public License v3.0 (AGPL-3.0)** (including `crates/loupe-client-core`) — see [`LICENSE`](LICENSE). Use of the **Loupe** name, app icons, and logos is governed by [`TRADEMARKS.md`](TRADEMARKS.md).
