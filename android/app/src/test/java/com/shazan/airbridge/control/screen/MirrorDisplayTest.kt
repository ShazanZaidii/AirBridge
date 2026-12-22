package com.shazan.airbridge.control.screen

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** The displays a computer offers in `mirror_info` (§8.7). */
class MirrorDisplayTest {
    private fun list(displays: String) = MirrorDisplay.list(JSONObject("""{"t":"mirror_info","displays":$displays}"""))

    @Test fun `two displays keep their order`() {
        val l = list("""[{"id":"a","name":"DELL","w":2560,"h":1440},{"id":"b","name":"","w":1920,"h":1080}]""")
        assertEquals(listOf(MirrorDisplay("a", "DELL", 2560, 1440), MirrorDisplay("b", "", 1920, 1080)), l)
    }

    @Test fun `one display is nothing to choose from`() = assertEquals(0, list("""[{"id":"a","w":1,"h":1}]""").size)

    @Test fun `an older computer doesn't say`() = assertEquals(0, MirrorDisplay.list(JSONObject("""{"t":"mirror_info"}""")).size)

    @Test fun `broken entries are left out`() =
        assertEquals(listOf("a", "b"), list("""[{"id":"a"},7,{"name":"no id"},{"id":""},{"id":"b"}]""").map { it.id })

    @Test fun `long names and lists are cut`() {
        val l = list((1..30).joinToString(",", "[", "]") { """{"id":"d$it","name":"${"x".repeat(200)}"}""" })
        assertEquals(16, l.size)
        assertEquals(64, l[0].name.length)
    }
}
