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

The Gradle task always invokes `cargo-ndk` when requested. Gradle cannot
reliably track Cargo's complete dependency graph and generated native outputs;
Cargo performs its own incremental compilation. This prevents Gradle from
mistakenly packaging an older shared library after JNI exports have changed.

## Package the libraries into an APK

To opt the Rust build into the normal Android pre-build lifecycle:

```powershell
.\gradlew.bat :app:assembleDebug -PbuildRustAndroid=true
```

Without `-PbuildRustAndroid=true`, Gradle does not invoke cargo-ndk. The
existing Kotlin-only APK build remains unchanged.

## JNI smoke test and session lifecycle

The Kotlin wrapper is `RustNativeBridge`. It loads
`ohshootcleaner_core`, exposes `isBridgeCompatible()`, and wraps native
session creation, cancellation, progress snapshots, and destruction.

Progress is returned as a seven-element `LongArray` in this order:
`[runId, status, stage, completedStages, processedOperations,
totalOperations]`. A null progress result means the handle is invalid or JNI
could not create the array. Status and stage codes are defined in
`rust/src/jni_contract.rs`.

The lifecycle API is scaffolding only. It does not yet execute duplicate
scanning or transfer file descriptors. The production Kotlin scan path remains
unchanged.

## Scope

This milestone adds native session lifecycle calls only. MediaStore access,
descriptor ownership, duplicate scan execution, and result DTO conversion are
not connected to JNI yet.
