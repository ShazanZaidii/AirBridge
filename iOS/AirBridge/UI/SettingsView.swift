import SwiftUI

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var name = ""
    @AppStorage(ClipboardSync.autoSendKey) private var sendOnOpen = true
    @AppStorage(NotifCenter.notifsKey) private var notifs = true
    @AppStorage(NotifCenter.callsKey) private var calls = true
    @AppStorage(NotifCenter.bannersKey) private var banners = true
    @AppStorage(Surfaces.liveKey) private var live = true
    @AppStorage(PhotoSaver.key) private var savePhotos = false
    @AppStorage(WakeLink.key) private var wake = false
    @AppStorage(PeerManager.forgetInactiveKey) private var forgetInactive = false
    @State private var muted: [String] = []
    @ObservedObject private var language = Language.shared
    @State private var clips = 0
    /// Test hook: `-AirBridgeLanguage <search>` opens Settings › Language with that search typed (with `-AirBridgeTab 3`).
    @State private var testLanguageQuery = UserDefaults.standard.string(forKey: "AirBridgeLanguage")

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField(tr("Name"), text: $name)
                        .submitLabel(.done)
                        .onSubmit { model.rename(name) }
                } header: { Text(tr("This iPhone")) } footer: {
                    Text(tr("Your other devices show this name."))
                }

                Section {
                    NavigationLink { LanguagePickerView() } label: {
                        LabeledContent(tr("Language"), value: Language.name(language.chosen))
                    }
                }

                Section {
                    Toggle(tr("Send when I open AirBridge"), isOn: $sendOnOpen)
                    NavigationLink {
                        ScrollView { BackTapGuide().padding(20) }
                            .background(PageBackground())
                            .navigationTitle(tr("Double-tap to send"))
                    } label: {
                        LabeledContent(tr("Double-tap the back to send"),
                                       value: model.sendRun?.viaShortcut == true && model.sendRun?.ok == true ? tr("On") : tr("Set up"))
                    }
                    Toggle(tr("Send button on the Lock Screen"), isOn: $live)
                    NavigationLink(tr("More ways to send")) { WaysToSend() }
                    NavigationLink(tr("AirBridge keyboard")) { KeyboardGuide() }
                    if clips > 0 { Button(tr("Clear the keyboard's copied texts ({0})", clips)) { Surfaces.clearClips(); clips = 0 }.foregroundStyle(Ink.text) }
                    Button(tr("Stop the “Allow Paste” question")) { openAppSettings() }.foregroundStyle(Ink.text)
                } header: { Text(tr("Clipboard")) } footer: {
                    Text(tr("iOS lets apps read the clipboard only while they are open. To send without being asked each time, open Settings › AirBridge › Paste from Other Apps and choose Allow."))
                }

                Section {
                    Toggle(tr("Reach this iPhone when AirBridge is closed"), isOn: $wake)
                } header: { Text(tr("In the background")) } footer: {
                    Text(tr("Your computers signal over Bluetooth when something is waiting, and AirBridge wakes for a few seconds to collect it: what you copied, new notifications, files. Needs Bluetooth on both. If you swipe AirBridge away in the app switcher, iOS stops this until you open it again."))
                }
                .onChange(of: wake) { _, _ in WakeLink.shared.refresh() }

                Section {
                    Toggle(tr("Save photos and videos to Photos"), isOn: $savePhotos)
                } header: { Text(tr("Received files")) } footer: {
                    Text(tr("Everything you receive is in the Files app, under On My iPhone › AirBridge. This also adds pictures and videos to your library."))
                }
                .onChange(of: savePhotos) { _, on in if on { Task { if await !PhotoSaver.allowed() { savePhotos = false; model.notice(tr("Allow AirBridge to add photos in Settings first")) } } } }
                .onChange(of: live) { _, _ in Surfaces.live() }

                Section {
                    Toggle(tr("Notifications from my devices"), isOn: $notifs)
                    Toggle(tr("Calls on my Android phone"), isOn: $calls)
                    Toggle(tr("Banners on this iPhone"), isOn: $banners)
                } header: { Text(tr("Alerts")) } footer: {
                    Text(wake ? tr("Shown while AirBridge is open, and when a computer wakes it.") : tr("Shown while AirBridge is open or was just used."))
                }
                .onChange(of: notifs) { _, _ in NotifCenter.settingsChanged() }
                .onChange(of: calls) { _, _ in NotifCenter.settingsChanged() }

                if !muted.isEmpty {
                    Section {
                        ForEach(muted, id: \.self) { entry in
                            let parts = entry.split(separator: "|", maxSplits: 2).map(String.init)
                            let device = model.devices.first { $0.id == parts.first }?.name ?? tr("a device")
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(parts.count > 2 ? parts[2] : entry)
                                    Text(tr("from {0}", device)).font(.caption).foregroundStyle(Ink.tertiary)
                                }
                                Spacer()
                                Button(tr("Unmute")) { NotifCenter.unmute(entry); muted = NotifCenter.mutedApps }
                            }
                        }
                    } header: { Text(tr("Muted apps")) } footer: {
                        Text(tr("Hidden on this iPhone only. Press and hold a notification to mute its app."))
                    }
                }

                Section(tr("Paired devices")) {
                    if model.devices.isEmpty { Text(tr("None yet")).foregroundStyle(Ink.tertiary) }
                    ForEach(model.devices) { d in
                        HStack {
                            Image(systemName: Platform.symbol(d.plat, id: d.id)).frame(width: 26)
                            Text(d.name)
                            Spacer()
                            Text(d.connected ? tr("Connected") : tr("Offline")).foregroundStyle(Ink.tertiary)
                        }
                        .swipeActions {
                            Button(tr("Forget"), role: .destructive) { PeerManager.shared.forget(peerId: d.id) }
                        }
                    }
                    Toggle(tr("Forget inactive devices after 30 days"), isOn: $forgetInactive)
                }
                .onChange(of: forgetInactive) { _, on in if on { PeerManager.shared.sweepInactive() } }

                Section {
                    LabeledContent(tr("Version"), value: Proto.appVersion)
                    Button(tr("Show the setup guide again")) {
                        UserDefaults.standard.set(false, forKey: "SetupDone")
                        model.setupDone = false
                    }
                    .foregroundStyle(Ink.text)
                }
            }
            .scrollContentBackground(.hidden)
            .background(PageBackground())
            // Switches: a mid-grey track when on, so the white thumb stands out (the app's white tint made both white).
            .tint(Ink.toggleOn)
            .navigationTitle(tr("Settings"))
            .onAppear { name = model.deviceName; muted = NotifCenter.mutedApps; clips = Surfaces.clipCount }
            .navigationDestination(isPresented: Binding(get: { testLanguageQuery != nil }, set: { if !$0 { testLanguageQuery = nil } })) {
                LanguagePickerView(query: testLanguageQuery ?? "")
            }
        }
    }

    private func openAppSettings() {
        if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
    }
}

/// How to switch the AirBridge keyboard on: only the user can, in Settings.
struct KeyboardGuide: View {
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(tr("Paste what your computer copied into any app, and send what you copied here, without opening AirBridge."))
                    .font(.system(size: 16)).foregroundStyle(Ink.text)
                Card {
                    VStack(alignment: .leading, spacing: 14) {
                        step(1, tr("Open Settings › General › Keyboard › Keyboards › Add New Keyboard and choose AirBridge."))
                        step(2, tr("Tap AirBridge in that list and turn on Allow Full Access. Without it iOS keeps the keyboard away from your network and clipboard."))
                        step(3, tr("In any app, hold the globe key and pick AirBridge. Tap a text to insert it, then tap the globe to go back."))
                    }
                }
                Text(tr("iOS warns that a keyboard with full access could send what you type. This one has no letters to type on: the only thing it sends is your clipboard, when you press Send, straight to your own devices."))
                    .font(.system(size: 13)).foregroundStyle(Ink.secondary)
                Button(tr("Open Settings")) { if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) } }
                    .buttonStyle(PillButtonStyle())
            }
            .padding(20)
        }
        .background(PageBackground())
        .navigationTitle(tr("AirBridge keyboard"))
        .navigationBarTitleDisplayMode(.inline)
    }

    private func step(_ n: Int, _ t: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text("\(n)").font(.system(size: 15, weight: .semibold)).foregroundStyle(Ink.tertiary)
            Text(t).font(.system(size: 14)).foregroundStyle(Ink.text)
        }
    }
}

/// Every other place iOS lets a "Send clipboard" button live, and how to put it there.
struct WaysToSend: View {
    private struct Way: Identifiable { let id: String; let symbol: String; let text: String }
    private let ways = [
        Way(id: tr("Control Center"), symbol: "switch.2", text: tr("Swipe down from the top right, touch and hold an empty spot, tap Add a Control, search for AirBridge and pick Send Clipboard or Trackpad.")),
        Way(id: tr("Lock Screen button"), symbol: "lock.iphone", text: tr("Touch and hold the Lock Screen, tap Customise, remove the torch or camera button, then choose Send Clipboard from AirBridge.")),
        Way(id: tr("Action Button"), symbol: "button.vertical.left.press", text: tr("On an iPhone that has one: Settings › Action Button › Controls, then Send Clipboard.")),
        Way(id: tr("Home Screen widget"), symbol: "rectangle.grid.2x2", text: tr("Touch and hold the Home Screen, tap Edit › Add Widget and search for AirBridge. The wide one has a button for each device.")),
        Way(id: "Siri", symbol: "mic", text: tr("Say “Send clipboard with AirBridge”.")),
        Way(id: tr("An NFC sticker"), symbol: "wave.3.right.circle", text: tr("In Shortcuts, open Automation, tap +, choose NFC and scan a sticker. Pick Run Immediately, then the Send Clipboard shortcut. Tap your iPhone on the sticker by your keyboard and it’s sent.")),
    ]

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                ForEach(ways) { w in
                    Card {
                        HStack(alignment: .top, spacing: 14) {
                            Image(systemName: w.symbol).font(.system(size: 19)).foregroundStyle(Ink.text).frame(width: 28)
                            VStack(alignment: .leading, spacing: 5) {
                                Text(w.id).font(.system(size: 16, weight: .semibold)).foregroundStyle(Ink.text)
                                Text(w.text).font(.system(size: 14)).foregroundStyle(Ink.secondary)
                            }
                        }
                    }
                }
            }
            .padding(18)
        }
        .background(PageBackground())
        .navigationTitle(tr("More ways to send"))
        .navigationBarTitleDisplayMode(.inline)
    }
}
