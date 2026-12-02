package to.iris.drive.app

import java.io.ByteArrayOutputStream
import java.io.IOException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class DriveFileCopyTest {
    @Test
    fun knownSizeReportsProgressAndCopiesBytes() = runBlocking {
        val bytes = ByteArray(450_000) { (it % 251).toByte() }
        val output = ByteArrayOutputStream()
        val percents = mutableListOf<Int>()
        copyPickedFile(bytes.inputStream(), output, bytes.size.toLong(), percents::add)
        assertArrayEquals(bytes, output.toByteArray())
        assertTrue(percents.first() in 1..99)
        assertEquals(100, percents.last())
        assertEquals(percents.sorted().distinct(), percents)
    }

    @Test
    fun acceptsUnknownAndZeroLengthsWithoutInventingProgress() = runBlocking {
        for ((bytes, size) in listOf("picked".toByteArray() to null, byteArrayOf() to 0L)) {
            val output = ByteArrayOutputStream()
            copyPickedFile(bytes.inputStream(), output, size) { fail("Unexpected progress") }
            assertArrayEquals(bytes, output.toByteArray())
        }
    }

    @Test
    fun rejectsTruncatedInputBeforeItCanBeCommitted() {
        assertThrows(IOException::class.java) {
            runBlocking { copyPickedFile("ab".byteInputStream(), ByteArrayOutputStream(), 3L) {} }
        }
    }
}
