package io.github.bambi4k.oshootcleaner

import android.content.ContentValues
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

@RunWith(AndroidJUnit4::class)
class RustSessionCancellationTest {
    @Test
    fun descriptorOpenFailureMarksNativeVerificationIncomplete() = runBlocking {
        assertTrue("Rust JNI bridge must be loaded", RustNativeBridge.isBridgeCompatible())

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val bytes = ByteArray(4096) { (it % 239).toByte() }
        val files = List(4) { index ->
            File.createTempFile("rust-open-failure-$index-", ".bin", context.cacheDir)
                .also { it.writeBytes(bytes) }
        }
        val handle = RustNativeBridge.createVerificationSession()
        assertTrue("Native verification session creation failed", handle > 0L)

        try {
            val result = RustNativeBridge.verifyDuplicateCandidates(
                handle = handle,
                sizes = LongArray(4) { bytes.size.toLong() },
                candidates = listOf(
                    RustNativeCandidateGroup(
                        sizeBytes = bytes.size.toLong(),
                        fileIndices = intArrayOf(0, 1),
                    ),
                    RustNativeCandidateGroup(
                        sizeBytes = bytes.size.toLong(),
                        fileIndices = intArrayOf(2, 3),
                    ),
                ),
                descriptorProvider = RustNativeDescriptorProvider { index ->
                    if (index == 1) {
                        -1
                    } else {
                        ParcelFileDescriptor.open(
                            files[index],
                            ParcelFileDescriptor.MODE_READ_ONLY,
                        ).detachFd()
                    }
                },
            )

            assertTrue("Native verifier returned null", result != null)
            assertEquals(RustNativeBridge.STATUS_IO_FAILURE, result!!.status)
            assertEquals(1, result.failureCount)
            assertFalse("A result with descriptor failures must not be complete", result.isComplete)
            assertEquals(
                "Unaffected candidate group should still be verified internally",
                1,
                result.groups.size,
            )
            assertEquals(listOf(2, 3), result.groups.single().fileIndices.toList())
            assertEquals(4L, result.processedOperations)
            assertEquals(4L, result.totalOperations)
        } finally {
            try {
                assertEquals(RustNativeBridge.STATUS_OK, RustNativeBridge.destroySession(handle))
            } finally {
                files.forEach { it.delete() }
            }
        }
    }

    @Test
    fun incompleteNativeVerificationIsRejectedBeforeKotlinFallback() {
        val incomplete = RustNativeVerificationResult(
            status = RustNativeBridge.STATUS_IO_FAILURE,
            processedOperations = 4,
            totalOperations = 4,
            groups = listOf(
                RustNativeVerifiedGroup(
                    sizeBytes = 300_000,
                    wastedBytes = 300_000,
                    fileIndices = intArrayOf(0, 1),
                ),
            ),
            failureCount = 1,
        )

        assertFalse(incomplete.isComplete)
        assertNull(acceptedNativeDuplicateGroups(incomplete))
    }

    @Test
    fun fullHashDescriptorFailureRejectsRustAndKeepsKotlinFallback() = runBlocking {
        assertTrue("Rust JNI bridge must be loaded", RustNativeBridge.isBridgeCompatible())

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val resolver = context.contentResolver
        val bytes = ByteArray(300_000) { (it % 251).toByte() }
        val relativePath = "Download/OhShootRustFullHashFailure/"
        val insertedUris = mutableListOf<Uri>()
        var secondMediaId: String? = null
        val openCounts = ConcurrentHashMap<String, AtomicInteger>()
        val injectedFailure = AtomicBoolean(false)
        val acquisition = try {
            val firstUri = createPendingDownload(
                resolver,
                "OhShootRustFullHashFailure.bin",
                relativePath,
                bytes,
            ).also(insertedUris::add)
            val secondUri = createPendingDownload(
                resolver,
                "OhShootRustFullHashFailure (1).bin",
                relativePath,
                bytes,
            ).also(insertedUris::add)
            secondMediaId = secondUri.lastPathSegment
            DuplicateFinder.findDuplicatesAcquisitionWithDescriptorProviderForTest(
                context = context,
                scope = DuplicateScope.DEFAULT.copy(
                    includeImages = false,
                    includeVideos = false,
                    includeAudio = false,
                    includeDownloads = true,
                    includeInternal = true,
                    includeSdCard = false,
                ),
                descriptorProvider = { _, uri ->
                    val key = uri.toString()
                    val count = openCounts.computeIfAbsent(key) { AtomicInteger() }.incrementAndGet()
                    if (uri.lastPathSegment == secondMediaId && count == 2) {
                        injectedFailure.set(true)
                        -1
                    } else {
                        resolver.openFileDescriptor(uri, "r")?.use { it.detachFd() } ?: -1
                    }
                },
            )
        } finally {
            insertedUris.forEach { resolver.delete(it, null, null) }
        }

        assertTrue("The second full-hash descriptor open was not injected", injectedFailure.get())
        assertEquals(
            2,
            openCounts.entries
                .filter { Uri.parse(it.key).lastPathSegment == secondMediaId }
                .sumOf { it.value.get() },
        )
        assertEquals(AnalysisSectionStatus.COMPLETE, acquisition.status)
        val expectedNames = setOf(
            "OhShootRustFullHashFailure.bin",
            "OhShootRustFullHashFailure (1).bin",
        )
        val fallbackGroup = acquisition.data.orEmpty().singleOrNull { group ->
            group.files.map { it.name }.toSet() == expectedNames
        }
        assertTrue(
            "Kotlin fallback must preserve the injected full-hash duplicate group",
            fallbackGroup != null,
        )
    }

    private fun createPendingDownload(
        resolver: android.content.ContentResolver,
        displayName: String,
        relativePath: String,
        bytes: ByteArray,
    ): Uri {
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, displayName)
            put(MediaStore.MediaColumns.MIME_TYPE, "application/octet-stream")
            put(MediaStore.MediaColumns.RELATIVE_PATH, relativePath)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = requireNotNull(resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values))
        try {
            resolver.openOutputStream(uri, "w")!!.use { it.write(bytes) }
            resolver.update(
                uri,
                ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) },
                null,
                null,
            )
            return uri
        } catch (error: Throwable) {
            resolver.delete(uri, null, null)
            throw error
        }
    }

    @Test
    fun coroutineCancellationReachesJniAndDiscardsVerificationResult() = runBlocking {
        assertTrue("Rust JNI bridge must be loaded", RustNativeBridge.isBridgeCompatible())

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val bytes = ByteArray(16 * 1024) { (it % 251).toByte() }
        val first = File.createTempFile("rust-cancel-first-", ".bin", context.cacheDir)
        val second = File.createTempFile("rust-cancel-second-", ".bin", context.cacheDir)
        first.writeBytes(bytes)
        second.writeBytes(bytes)

        val enteredProvider = CountDownLatch(1)
        val cancellationForwarded = CountDownLatch(1)
        val forwardedStatus = AtomicInteger(-1)
        val destroyStatus = AtomicInteger(-1)
        val releaseProvider = CountDownLatch(1)
        val providerCalls = AtomicInteger()
        val verificationResult = AtomicReference<RustNativeVerificationResult?>(null)
        val verificationFailure = AtomicReference<Throwable?>(null)
        val handle = RustNativeBridge.createVerificationSession()
        assertTrue("Native verification session creation failed", handle > 0L)

        val verificationJob = launch(Dispatchers.IO) {
            val cancellationJob: Job? = currentCoroutineContext()[Job]
            val cancellation = registerNativeSessionCancellation(
                cancellationJob,
                handle,
            ) { status ->
                forwardedStatus.set(status)
                cancellationForwarded.countDown()
            }
            try {
                verificationResult.set(
                    RustNativeBridge.verifyDuplicateCandidates(
                        handle = handle,
                        sizes = longArrayOf(bytes.size.toLong(), bytes.size.toLong()),
                        candidates = listOf(
                            RustNativeCandidateGroup(
                                sizeBytes = bytes.size.toLong(),
                                fileIndices = intArrayOf(0, 1),
                            ),
                        ),
                        descriptorProvider = RustNativeDescriptorProvider { index ->
                            if (providerCalls.getAndIncrement() == 0) {
                                enteredProvider.countDown()
                                check(releaseProvider.await(10, TimeUnit.SECONDS)) {
                                    "Test did not release the descriptor provider"
                                }
                            }
                            val file = if (index == 0) first else second
                            ParcelFileDescriptor.open(
                                file,
                                ParcelFileDescriptor.MODE_READ_ONLY,
                            ).detachFd()
                        },
                    ),
                )
            } catch (error: Throwable) {
                verificationFailure.set(error)
            } finally {
                cancellation?.dispose()
                destroyStatus.set(RustNativeBridge.destroySession(handle))
            }
        }

        try {
            assertTrue(
                "JNI verification never reached the controlled descriptor callback",
                enteredProvider.await(10, TimeUnit.SECONDS),
            )

            verificationJob.cancel()
            assertTrue(
                "Coroutine cancellation callback did not reach native cancelSession",
                cancellationForwarded.await(5, TimeUnit.SECONDS),
            )
            assertEquals(RustNativeBridge.STATUS_OK, forwardedStatus.get())

            val cancelling = RustNativeBridge.sessionProgress(handle)
            assertFalse("Native session disappeared before cleanup", cancelling == null)
            assertEquals(
                "Native session did not enter cancelling state",
                2,
                cancelling!!.status,
            )

            releaseProvider.countDown()
            verificationJob.join()

            assertNull("Cancelled verification must not publish a result", verificationResult.get())
            assertNull("Verification should stop without throwing into the caller", verificationFailure.get())
            assertTrue("Descriptor callback was not exercised", providerCalls.get() >= 1)
            assertEquals(RustNativeBridge.STATUS_OK, destroyStatus.get())
            assertNull(
                "Worker cleanup must invalidate the native session handle",
                RustNativeBridge.sessionProgress(handle),
            )
        } finally {
            releaseProvider.countDown()
            verificationJob.cancelAndJoin()
            // Fallback cleanup only covers an assertion/timeout before the worker
            // reaches its own finally block. The normal assertion checks worker cleanup.
            if (RustNativeBridge.sessionProgress(handle) != null) {
                RustNativeBridge.destroySession(handle)
            }
            first.delete()
            second.delete()
        }
    }

    @Test
    fun coroutineCancellationInterruptsPollableDescriptorRead() = runBlocking {
        assertTrue("Rust JNI bridge must be loaded", RustNativeBridge.isBridgeCompatible())

        val pipe = ParcelFileDescriptor.createPipe()
        val readEnd = pipe[0]
        val writeEnd = pipe[1]
        val descriptorRequested = CountDownLatch(1)
        val cancellationForwarded = CountDownLatch(1)
        val workerFinished = CountDownLatch(1)
        val forwardedStatus = AtomicInteger(-1)
        val destroyStatus = AtomicInteger(-1)
        val verificationResult = AtomicReference<RustNativeVerificationResult?>(null)
        val handle = RustNativeBridge.createVerificationSession()
        assertTrue("Native verification session creation failed", handle > 0L)

        val worker = launch(Dispatchers.IO) {
            val cancellationJob = currentCoroutineContext()[Job]
            val cancellation = registerNativeSessionCancellation(
                cancellationJob,
                handle,
            ) { status ->
                forwardedStatus.set(status)
                cancellationForwarded.countDown()
            }
            try {
                verificationResult.set(
                    RustNativeBridge.verifyDuplicateCandidates(
                        handle = handle,
                        sizes = longArrayOf(4096L, 4096L),
                        candidates = listOf(
                            RustNativeCandidateGroup(
                                sizeBytes = 4096L,
                                fileIndices = intArrayOf(0, 1),
                            ),
                        ),
                        descriptorProvider = RustNativeDescriptorProvider {
                            descriptorRequested.countDown()
                            // Keep the write end open and send no bytes. The
                            // native read must remain pending until cancelled.
                            readEnd.detachFd()
                        },
                    ),
                )
            } finally {
                cancellation?.dispose()
                destroyStatus.set(RustNativeBridge.destroySession(handle))
                workerFinished.countDown()
            }
        }

        try {
            assertTrue(
                "JNI verification never requested the pipe descriptor",
                descriptorRequested.await(10, TimeUnit.SECONDS),
            )
            // Give the native worker time to enter its poll/read loop. The
            // writer remains open so EOF cannot accidentally release it.
            SystemClock.sleep(150)
            worker.cancel()

            assertTrue(
                "Coroutine cancellation was not forwarded to the native session",
                cancellationForwarded.await(5, TimeUnit.SECONDS),
            )
            assertEquals(RustNativeBridge.STATUS_OK, forwardedStatus.get())
            assertTrue(
                "Native descriptor read did not stop while the pipe writer remained open",
                workerFinished.await(2, TimeUnit.SECONDS),
            )
            assertNull(
                "Cancelled verification must not publish a result",
                verificationResult.get(),
            )
            assertEquals(RustNativeBridge.STATUS_OK, destroyStatus.get())
        } finally {
            // If an assertion fails, closing the writer prevents a broken
            // implementation from leaving the instrumentation worker blocked.
            writeEnd.close()
            worker.cancelAndJoin()
            if (RustNativeBridge.sessionProgress(handle) != null) {
                RustNativeBridge.destroySession(handle)
            }
        }
    }

    @Test
    fun repeatedSessionCancellationAndDestructionKeepsHandlesIsolated() {
        assertTrue("Rust JNI bridge must be loaded", RustNativeBridge.isBridgeCompatible())

        repeat(64) { iteration ->
            val handle = RustNativeBridge.createVerificationSession()
            assertTrue("Session creation failed at iteration $iteration", handle > 0L)

            assertEquals(
                "Cancellation failed at iteration $iteration",
                RustNativeBridge.STATUS_OK,
                RustNativeBridge.cancelSession(handle),
            )
            assertEquals(
                "Session did not enter cancelling state at iteration $iteration",
                2,
                RustNativeBridge.sessionProgress(handle)?.status,
            )
            assertEquals(
                "Session destruction failed at iteration $iteration",
                RustNativeBridge.STATUS_OK,
                RustNativeBridge.destroySession(handle),
            )
            assertNull(
                "Destroyed handle remained accessible at iteration $iteration",
                RustNativeBridge.sessionProgress(handle),
            )
            assertEquals(
                "Destroyed handle accepted another cancellation at iteration $iteration",
                RustNativeBridge.STATUS_INVALID_HANDLE,
                RustNativeBridge.cancelSession(handle),
            )
        }
    }

}
