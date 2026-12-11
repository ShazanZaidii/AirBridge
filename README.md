# AirBridge

[![Latest release](https://img.shields.io/github/v/release/ShazanZaidii/AirBridge?label=release&color=333)](https://github.com/ShazanZaidii/AirBridge/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/ShazanZaidii/AirBridge/total?color=333)](https://github.com/ShazanZaidii/AirBridge/releases)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-333)](LICENSE.md)
[![Platforms](https://img.shields.io/badge/Android%20%C2%B7%20macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-333)](#download)

Copy on your phone, paste on your laptop. Push your mouse off the edge of the Mac and keep going on the Windows PC. Answer
your Android's calls from Linux. AirBridge does what Apple's devices do for each other, for the devices you actually own.

It runs on your own Wi-Fi. No account, no cloud, no server, nothing collected.

[Website](https://shazanzaidi.com/airbridge/) · [Download](#download) · [What it does](#what-it-does) · [Protocol](docs/protocol.md) · [Report a bug](https://github.com/ShazanZaidii/AirBridge/issues)

## Download

| | Get it | Needs |
|---|---|---|
| **Android** | [AirBridge-Android.apk](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Android.apk) | Android 8.0 or newer |
| **macOS** | [AirBridge-macOS.zip](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-macOS.zip) | Apple silicon, macOS 26.1 or newer |
| **Windows** | [AirBridge-Windows.zip](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Windows.zip) ([smaller, needs .NET 8](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Windows-needs-dotnet8.zip)) | Windows 10 (2004) or 11, 64-bit |
| **Linux** | [x86_64 AppImage](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Linux-x86_64.AppImage) · [ARM64 AppImage](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Linux-aarch64.AppImage) | X11 or Wayland (GNOME, KDE, Sway, Hyprland…) |
| **iOS** | In development | |

Put two devices on the same Wi-Fi, open AirBridge on both, and pick the other one from the list. Scan the QR code or
check that both screens show the same digits. That's the only setup. Each app then walks you through the permissions it
needs, one at a time.

## What it does

**Clipboard.** Copy text, a picture or a few files on one device and paste on another. Between computers it just happens.
Android only lets apps read the clipboard while they're in front, so the phone also has a floating bubble and a quick
settings tile for the times it can't send by itself.

**Files.** Send anything, any size, to any paired device. Or drag files off the edge of your screen and drop them on the
next one. About 75–85 MB/s between a Mac and a phone on Wi-Fi 6, encrypted ([numbers](#how-fast-it-is)).

**One keyboard and mouse.** Arrange your screens once, then move the pointer across the edge onto another computer or
your Android phone, like Universal Control. Your phone can also be a trackpad and keyboard for any computer.

**Calls and notifications.** Your phone's notifications show on your computers: reply, clear, press their buttons. Calls
ring on the computer you're using (only one of them), and you can answer, decline or end them there. On Windows and
Linux you can also talk through the computer's mic and speakers. Computers share their own notifications with each other
too.

**Screen mirroring.** Your phone's screen in a window on your computer, controlled with the mouse and keyboard. Any
computer's screen on your phone or on another computer. Pro mirroring (one-time setup over wireless debugging) is
smoother and doesn't need the phone to ask every time.

**Unlock with Touch ID.** A Mac can open your locked phone with its fingerprint reader. It uses Android's own Extend
Unlock, so AirBridge never stores or types your PIN.

**Screen time and batteries.** Every device's screen time on one page, and every device's battery in widgets: the Mac's
Notification Center, Windows 11's widget board, and on the Linux desktop.

**AirWeb.** Show a QR code and anyone on the same Wi-Fi can swap files with you from a browser. Nothing to install on
their side.

### Which device does what

| | Android | macOS | Windows | Linux |
|---|:-:|:-:|:-:|:-:|
| Send and receive files, drag them across screens | ✓ | ✓ | ✓ | ✓ ¹ |
| Shared clipboard (text, pictures, files) | ✓ | ✓ | ✓ | ✓ |
| Lead the keyboard and mouse onto other screens | | ✓ | ✓ | ✓ |
| Be controlled by another device | ✓ | ✓ | ✓ | ✓ |
| Phone as a trackpad and keyboard | ✓ | | | |
| Phone notifications and calls | | ✓ | ✓ | ✓ |
| Talk on the computer during a call | | ² | ✓ ³ | ✓ ³ |
| Its own notifications on your other devices | ✓ | ✓ | ✓ | ✓ |
| Mirror a phone and control it, Pro mirroring | | ✓ | ✓ | ✓ |
| Share its screen with other devices | ✓ | ✓ | ✓ | ✓ |
| Unlock the phone with a fingerprint | | ✓ | | |
| Its screen time on every device | ✓ | ✓ | ✓ | ✓ |
| Battery widgets for all your devices | | ✓ | ✓ ⁴ | ✓ |
| AirWeb (files with any browser) | ✓ | ✓ | ✓ | ✓ |

¹ On Wayland a drag can't follow the pointer onto another screen (Wayland doesn't let apps see a drag outside their own windows); you drop on AirBridge's dock instead.

² macOS doesn't let apps carry a phone call's Bluetooth audio, so on a Mac the call's audio stays on the phone.

³ New in 3.3 and not yet tried with many phones: tell us how it goes.

⁴ Windows 11 22H2 or newer, with Microsoft's Windows App Runtime (the app links to it).

## Privacy and security

- No server, no account, no analytics. Data goes from one of your devices to another over your network and nowhere else.
- Devices pair once (QR code, or matching digits on both screens). After that everything is encrypted: an ECDH key
  exchange, then AES-256-GCM. The details are in [docs/protocol.md](docs/protocol.md).
- The Android remote-control services switch themselves off while a banking or payment app is open.
- There hasn't been an outside security audit yet. The code and the protocol are open so anyone can check.

## How fast it is

Files between a MacBook Pro (M1 Pro) and a vivo V2404 on the phone's 5 GHz hotspot (Wi-Fi 6, 1200 Mbps link), 300 MB to
1 GB files, MB/s:

| | Mac → Android | Android → Mac |
|---|---|---|
| AirBridge | 60–87 | 73–78 |
| The Wi-Fi link itself (raw TCP, nothing saved) | 72–87 | 75–76 |
| LocalSend ¹ | ~12 | ~23 |

AirBridge moves files about as fast as the Wi-Fi carries them, encrypted. ¹ From LocalSend issue
[#384](https://github.com/localsend/localsend/issues/384) (a similar setup, not the same devices).

## Build it yourself

| | |
|---|---|
| Android | `cd android && ./gradlew assembleDebug` (or open `android/` in Android Studio) |
| macOS | open `macOS/AirBridge.xcodeproj` in Xcode 26 and run |
| Windows | `dotnet build windows/AirBridge/AirBridge.csproj -r win-x64 -p:Platform=x64` (.NET 8 SDK) |
| Linux | `cd linux && cargo build --release` (Rust; see [linux/README.md](linux/README.md) for the packages it needs) |

Every app speaks the same documented protocol, [docs/protocol.md](docs/protocol.md). That's also where to start if you
want to write a client for something else.

## Questions

**Do I need internet?** No. Devices talk to each other directly on the same network. Some guest and public Wi-Fi blocks
that; a phone hotspot works around it.

**Does the phone have to be unlocked or open?** No. AirBridge runs in the background. Android asks for a few permissions
(notification access, accessibility for remote control) and the app explains each one before it asks.

**Is it like KDE Connect or LocalSend?** Same spirit. AirBridge puts its effort into things those don't do: moving the
mouse across screens, dragging files between devices, mirroring, calls with audio on the computer, widgets.

**What about iPhone?** The iOS app is in development. iOS keeps apps away from some of what AirBridge needs (like
controlling the phone), so it will do less than Android.

**Is it free?** Yes, and it stays open: it's licensed under the [GNU AGPL v3](LICENSE.md).

AirBridge is an independent project, not affiliated with Apple. Apple names are only used to describe what a feature is
like.

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/ShazanZaidii/AirBridge/issues), and pull requests too.
Commits start with the folder they touch (`android:`, `macOS:`, `windows:`, `linux:`, `iOS:`, `repo:`).

## A note from me

(writing this at 2am on August 14th)

AirBridge is a cross platform tool that allows you to:
- Discover AirBridge devices nearby (should be on same network, Supported Devices - Android, MacOS, Windows)
- Once connected, have shared clipboard,
- Send media in one click like AirDrop,
- Control your mac from Android or Android from Mac 


Also, NO DATA IS COLLECTED. The source code is completely opensource and you are free to inspect. There is literally no server/ DB connected. 


The Windows version is here now, in the `windows/` folder. It sat on my drive in a different city for a while, which is why it took so long. The build will show up in the releases tab once I publish it :) 

Also yes, the Linux app is in development now. But i cant promise about the iOS support as the app needs several "Trust me bro" permissions.. haha, such as - Accessibility to control device remotely, Clipboard access to actually share clipboard data, Draw over other apps and all. But yeah i will give it a shot.

The android and macOS release can be found in the releases tab.

And if you are asking for a tutorial, please try to discover the app yourself. 😤 (I will attach once i have the windows and linux release with me..) 
