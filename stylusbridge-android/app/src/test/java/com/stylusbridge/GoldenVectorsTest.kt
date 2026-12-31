package com.stylusbridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class GoldenVectorsTest {
    private fun fixture(name: String): List<String> {
        var dir: File? = File(System.getProperty("user.dir")!!).absoluteFile
        while (dir != null) {
            val file = File(dir, "stylusbridge-core/tests/fixtures/$name")
            if (file.isFile) return file.readLines()
            dir = dir.parentFile
        }
        error("fixture $name not found from ${System.getProperty("user.dir")}")
    }

    private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it) }

    private fun unhex(text: String) = ByteArray(text.length / 2) { i ->
        text.substring(i * 2, i * 2 + 2).toInt(16).toByte()
    }

    @Test fun cryptoMatchesGolden() {
        val fields = fixture("crypto.txt").map { it.trim() }
            .filter { it.isNotEmpty() && !it.startsWith("#") }
            .associate { it.substringBefore(' ') to it.substringAfter(' ') }
        val password = fields.getValue("password")
        val tabletNonce = unhex(fields.getValue("tablet_nonce"))
        val pcNonce = unhex(fields.getValue("pc_nonce"))
        assertEquals(fields.getValue("pc_proof"),
            hex(WifiHandshake.mac(password, "pc", tabletNonce, pcNonce)))
        assertEquals(fields.getValue("tablet_proof"),
            hex(WifiHandshake.mac(password, "tablet", tabletNonce, pcNonce)))
    }

    @Test fun tiltMatchesGolden() {
        val lines = fixture("tilt.txt").map { it.trim() }
            .filter { it.isNotEmpty() && !it.startsWith("#") }
        assertTrue(lines.isNotEmpty())
        for (line in lines) {
            val parts = line.split(' ')
            assertEquals(4, parts.size)
            val tilt = Float.fromBits(parts[0].toLong(16).toInt())
            val orientation = Float.fromBits(parts[1].toLong(16).toInt())
            assertEquals("x for $line", parts[2].toInt(), StylusTilt.xDegrees(tilt, orientation))
            assertEquals("y for $line", parts[3].toInt(), StylusTilt.yDegrees(tilt, orientation))
        }
    }
}
