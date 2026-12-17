package io.github.bambi4k.oshootcleaner

import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.media.AudioManager
import android.net.Uri
import android.provider.Settings

object PresetManager {

    enum class Preset { POWER_SAVING, BALANCED, PERFORMANCE }

    fun hasWriteSettingsAccess(context: Context): Boolean =
        Settings.System.canWrite(context)

    fun requestWriteSettingsAccess(context: Context) {
        val intent = Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS).apply {
            data = Uri.parse("package:${context.packageName}")
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
    }

    fun hasNotificationPolicyAccess(context: Context): Boolean {
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        return nm.isNotificationPolicyAccessGranted
    }

    fun requestNotificationPolicyAccess(context: Context) {
        val intent = Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS)
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
    }

    fun apply(context: Context, preset: Preset): List<String> {
        val lines = mutableListOf<String>()
        val resolver = context.contentResolver

        if (hasWriteSettingsAccess(context)) {
            // 1. Screen Brightness percentage (15%, 50%, 100%)
            // Check if automatic brightness is on first; if so, skip brightness modification
            val autoBrightness = try {
                Settings.System.getInt(resolver, Settings.System.SCREEN_BRIGHTNESS_MODE, Settings.System.SCREEN_BRIGHTNESS_MODE_AUTOMATIC) == Settings.System.SCREEN_BRIGHTNESS_MODE_AUTOMATIC
            } catch (e: Exception) {
                false
            }

            if (autoBrightness) {
                lines += context.getString(R.string.perf_action_brightness_mode_skipped)
            } else {
                val brightnessPct = when (preset) {
                    Preset.POWER_SAVING -> 15
                    Preset.BALANCED -> 50
                    Preset.PERFORMANCE -> 100
                }
                val rawBrightness = (brightnessPct * 255 / 100).coerceIn(1, 255)
                try {
                    Settings.System.putInt(resolver, Settings.System.SCREEN_BRIGHTNESS, rawBrightness)
                    lines += context.getString(R.string.perf_action_brightness, brightnessPct)
                } catch (e: Exception) {
                    // Ignore if setting fails (OEM restrictions, etc.)
                }
            }

            // 2. Screen off timeout (15s, 30s, 600s / 10min)
            val timeoutMs = when (preset) {
                Preset.POWER_SAVING -> 15_000
                Preset.BALANCED -> 30_000
                Preset.PERFORMANCE -> 600_000
            }
            val timeoutDesc = if (timeoutMs >= 60_000) {
                "${timeoutMs / 60_000}m"
            } else {
                "${timeoutMs / 1000}s"
            }
            try {
                Settings.System.putInt(resolver, Settings.System.SCREEN_OFF_TIMEOUT, timeoutMs)
                lines += context.getString(R.string.perf_action_timeout, timeoutDesc)
            } catch (e: Exception) {
                // Ignore if setting fails (OEM restrictions, etc.)
            }

            // 3. Haptic feedback enabled (0 or 1)
            val hapticsEnabled = when (preset) {
                Preset.POWER_SAVING -> 0
                Preset.BALANCED -> 1
                Preset.PERFORMANCE -> 1
            }
            try {
                Settings.System.putInt(resolver, Settings.System.HAPTIC_FEEDBACK_ENABLED, hapticsEnabled)
                lines += if (hapticsEnabled == 1) {
                    context.getString(R.string.perf_action_haptics_on)
                } else {
                    context.getString(R.string.perf_action_haptics_off)
                }
            } catch (e: Exception) {
                // Ignore if setting fails (OEM restrictions, etc.)
            }

            // 4. Sound effects / touch sounds enabled (0 or 1)
            val touchSoundsEnabled = when (preset) {
                Preset.POWER_SAVING -> 0
                Preset.BALANCED -> 0
                Preset.PERFORMANCE -> 1
            }
            try {
                Settings.System.putInt(resolver, Settings.System.SOUND_EFFECTS_ENABLED, touchSoundsEnabled)
                lines += if (touchSoundsEnabled == 1) {
                    context.getString(R.string.perf_action_touch_sounds_on)
                } else {
                    context.getString(R.string.perf_action_touch_sounds_off)
                }
            } catch (e: Exception) {
                // Ignore if setting fails (OEM restrictions, etc.)
            }

            // 5. Vibrate when ringing (0 or 1)
            val vibrateRinging = when (preset) {
                Preset.POWER_SAVING -> 0
                Preset.BALANCED -> 1
                Preset.PERFORMANCE -> 1
            }
            try {
                Settings.System.putInt(resolver, Settings.System.VIBRATE_WHEN_RINGING, vibrateRinging)
                lines += if (vibrateRinging == 1) {
                    context.getString(R.string.perf_action_vibrate_ring_on)
                } else {
                    context.getString(R.string.perf_action_vibrate_ring_off)
                }
            } catch (_: Exception) {
                // Some OEMs restrict VIBRATE_WHEN_RINGING or store it in Settings.Global
            }

            // 6. Media volume via AudioManager (30%, 60%, 80%)
            val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
            if (audioManager != null) {
                val maxVolume = audioManager.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
                if (maxVolume > 0) {
                    val volumePct = when (preset) {
                        Preset.POWER_SAVING -> 30
                        Preset.BALANCED -> 60
                        Preset.PERFORMANCE -> 80
                    }
                    val targetVolume = ((maxVolume * volumePct) / 100).coerceIn(0, maxVolume)
                    try {
                        audioManager.setStreamVolume(AudioManager.STREAM_MUSIC, targetVolume, 0)
                        lines += context.getString(R.string.perf_action_media_volume, volumePct)
                    } catch (e: Exception) {
                        // Ignore if setting fails
                    }
                }
            }

        } else {
            lines += context.getString(R.string.perf_action_write_settings_skipped)
        }

        // NOTE: DND is no longer modified automatically per preset; it has its own standalone toggle row in PerformanceTab.

        lines += ""
        when (preset) {
            Preset.POWER_SAVING -> {
                lines += context.getString(R.string.perf_manual_battery_saver_on)
                lines += context.getString(R.string.perf_manual_refresh_low)
                lines += context.getString(R.string.perf_manual_anim_scale, "0.5x")
            }
            Preset.BALANCED -> {
                lines += context.getString(R.string.perf_manual_battery_saver_off)
                lines += context.getString(R.string.perf_manual_refresh_default)
                lines += context.getString(R.string.perf_manual_anim_scale, "1x")
            }
            Preset.PERFORMANCE -> {
                lines += context.getString(R.string.perf_manual_battery_saver_off)
                lines += context.getString(R.string.perf_manual_refresh_high)
                lines += context.getString(R.string.perf_manual_anim_scale, "off")
            }
        }
        return lines
    }
}
