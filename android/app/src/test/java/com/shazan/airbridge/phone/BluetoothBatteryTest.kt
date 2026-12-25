package com.shazan.airbridge.phone

import org.junit.Assert.assertEquals
import org.junit.Test

class BluetoothBatteryTest {
    @Test fun classifyKindMatchesNativeMacOsIconography() {
        assertEquals("earbuds", BluetoothBattery.classifyKind(0, 0, "AirPods Pro"))
        assertEquals(
            "earbuds",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET,
                "Shazan's AirPods (3rd generation)",
            ),
        )
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_WEARABLE_HEADSET,
                "realme Buds Wireless 3",
            ),
        )
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "realme Buds Wireless 3"))
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Galaxy Buds2 Pro"))
        assertEquals("headphones", BluetoothBattery.classifyKind(0, 0, "Sony WF-1000XM5"))
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(
                BluetoothBattery.MAJOR_AUDIO_VIDEO,
                BluetoothBattery.DEVICE_AUDIO_VIDEO_HEADPHONES,
                "Generic Headset",
            ),
        )
        assertEquals(
            "headphones",
            BluetoothBattery.classifyKind(BluetoothBattery.MAJOR_AUDIO_VIDEO, 0, "BT Audio"),
        )
        assertEquals("watch", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_WEARABLE_WRIST_WATCH, "Watch"))
        assertEquals("speaker", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_AUDIO_VIDEO_LOUDSPEAKER, "Speaker"))
        assertEquals("keyboard", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_PERIPHERAL_KEYBOARD, "Keyboard"))
        assertEquals("mouse", BluetoothBattery.classifyKind(0, BluetoothBattery.DEVICE_PERIPHERAL_POINTING, "Mouse"))
        assertEquals("accessory", BluetoothBattery.classifyKind(0, 0, "Unknown Gadget"))
    }

    @Test fun normalizeAddressCanonicalizesColonAndHyphenMacs() {
        assertEquals("98:47:44:ed:65:52", BluetoothBattery.normalizeAddress("98:47:44:ED:65:52"))
        assertEquals("98:47:44:ed:65:52", BluetoothBattery.normalizeAddress("  98-47-44-ED-65-52 "))
        assertEquals("", BluetoothBattery.normalizeAddress(null))
        assertEquals("", BluetoothBattery.normalizeAddress(""))
        assertEquals("", BluetoothBattery.normalizeAddress("not-a-mac"))
    }

    @Test fun accessorySupportsHardwareNameAndAddressDefaults() {
        val simple = BluetoothBattery.Accessory(id = "bt:98:47:44:ed:65:52", name = "My Buds", kind = "headphones", pct = 60)
        assertEquals("", simple.hardwareName)
        assertEquals("", simple.address)

        val full = BluetoothBattery.Accessory(
            id = "bt:98:47:44:ed:65:52",
            name = "My Buds",
            kind = "headphones",
            pct = 60,
            charging = false,
            hardwareName = "realme Buds Wireless 3",
            address = "98:47:44:ed:65:52",
        )
        val arr = BluetoothBattery.toJsonArray(listOf(full))
        assertEquals(1, arr.length())
        assertEquals("bt:98:47:44:ed:65:52", arr.getJSONObject(0).getString("id"))
        assertEquals("My Buds", arr.getJSONObject(0).getString("name"))
        assertEquals("headphones", arr.getJSONObject(0).getString("kind"))
        assertEquals(60, arr.getJSONObject(0).getInt("pct"))
    }
}
