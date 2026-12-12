package com.shazan.airbridge.phone.unlock

/** Play build: no app-lock watching (§16 is sideload-only). The accessibility service calls [onEvent]; it is a no-op. */
object AppLockWatch {
    fun onEvent(type: Int, pkg: CharSequence?, cls: CharSequence?) {}
}
