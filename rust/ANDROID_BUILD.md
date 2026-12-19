# Building the Rust core for Android

The Android native build is opt-in. Normal Gradle builds and desktop Rust
workflows do not invoke the Android toolchain.

## Prerequisites

- Android Studio with an Android SDK and NDK installed.
- Rust toolchain.
- `cargo-ndk`:

  ```powershell
  cargo install cargo-ndk
  ```

- The NDK path available through `ANDROID_NDK_HOME` or
  `ANDROID_NDK_ROOT`. If Android Studio manages the NDK, set one of these
  variables to the installed NDK directory.

## Build the shared libraries

From the repository root in PowerShell:

```powershell
.\gradlew.bat :app:buildRustAndroid
```

The task builds release libraries for:

- `arm64-v8a` (modern physical Android devices)
- `armeabi-v7a`
- `x86_64` (Android emulators)

Output is generated under `app/build/generated/rustJniLibs` and is not
committed to Git.

## Package the libraries into an APK

To opt the Rust build into the normal Android pre-build lifecycle:

```powershell
.\gradlew.bat :app:assembleDebug -PbuildRustAndroid=true
```

Without `-PbuildRustAndroid=true`, Gradle does not invoke cargo-ndk. The
existing Kotlin-only APK build remains unchanged.

## JNI smoke-test entry point

The Kotlin wrapper is `RustNativeBridge`. It loads
`ohshootcleaner_core` and exposes `isBridgeCompatible()`, which compares the
native bridge version with the Kotlin contract version.

The wrapper is deliberately not called by production code yet. Once the
shared library has been built and packaged, a debug-only test can call it to
verify that the APK loads the correct ABI and resolves the JNI symbol.

## Scope

This is build and bridge scaffolding only. Duplicate scanning, MediaStore
access, descriptor ownership, cancellation handles, and result DTOs are not
connected to JNI in this step.

## Contract-only milestone

The native duplicate-scan DTO contract is in rust/src/jni_contract.rs.
This stage adds no JNI scan entry points and no descriptor handoff. The
existing nativeBridgeVersion() smoke-test method remains unchanged.
