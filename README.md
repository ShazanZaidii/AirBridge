# AirBridge

![A Mac, a Windows PC, a Linux laptop, an Android phone and an iPhone, all connected](docs/airbridge.jpg)

[![Latest release](https://img.shields.io/github/v/release/ShazanZaidii/AirBridge?label=release&color=333)](https://github.com/ShazanZaidii/AirBridge/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/ShazanZaidii/AirBridge/total?color=333)](https://github.com/ShazanZaidii/AirBridge/releases)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-333)](LICENSE.md)

My devices all run different systems, and the nice "it just works" stuff only works when everything you own has the same
logo on it. So I built AirBridge, which doesn't care about the logo.

Copy on one device, paste on another. Push your mouse off the edge of one screen and it shows up on the next. Your phone
rings, and you answer on your computer. It works between Android, iPhone, Mac, Windows and Linux.

Everything goes over your own Wi-Fi. There's no account, no cloud, and nothing is collected.

[Website](https://shazanzaidi.com/airbridge/) · [Report a bug](https://github.com/ShazanZaidii/AirBridge/issues)

## Download

| | | First time you open it |
|---|---|---|
| **Android** | [APK](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Android.apk) | Allow installs from your browser if it asks. If Play Protect blocks it, see below |
| **Windows** | [Installer](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Windows-x64.exe) ([ARM](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Windows-ARM64.exe)) | If Windows warns you: More info › Run anyway |
| **Mac** | [DMG](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-macOS.dmg) | If it won't open: System Settings › Privacy & Security › Open Anyway |
| **Linux** | [AppImage](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Linux-x86_64.AppImage) ([ARM](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-Linux-aarch64.AppImage)) | Allow it to run as a program, then open it |
| **iPhone, iPad** | [IPA](https://github.com/ShazanZaidii/AirBridge/releases/latest/download/AirBridge-iOS-unsigned.ipa) | Install it with AltStore or Sideloadly |

You need Android 8, Windows 10, macOS 26.1 on Apple silicon, or iOS 18, or anything newer. Windows and
the Mac warn you because I haven't paid for the certificates that make the warnings go away.

**If Play Protect blocks the Android app** and only offers "Got it": Google blocks apps from outside the Play Store
that ask for notification or accessibility access, and AirBridge needs both. Open the Play Store, tap your profile
picture › Play Protect › ⚙️, turn off "Scan apps with Play Protect", install the APK, then turn the scan back on.
If a switch is greyed out later: Settings › Apps › AirBridge › ⋮ › Allow restricted settings.

**Watch the whole Android setup**, from install to pairing, on a fresh phone:

[![Setting up AirBridge on Android](https://shazanzaidi.com/airbridge/setup-video.jpg)](https://youtu.be/Z-OAOSxYvUE)

Then:

1. Open AirBridge on two devices on the same Wi-Fi.
2. Pick one from the other's list.
3. Scan the QR code, or check that both screens show the same digits.

That's all the setup there is. The app asks for the permissions it needs one by one, and tells you why.

## What it does

- **One clipboard.** Text, pictures and files. Copy here, paste there.
- **Files of any size.** Send them, or just drag them off the edge of your screen onto the next one. They go about as fast
  as [your Wi-Fi can carry them](docs/what-works-where.md#how-fast-it-is).
- **One mouse and keyboard** for all your computers and your Android phone. Or the other way round: your phone as the
  trackpad.
- **Calls and notifications on your computer.** Answer, reply or clear them there. If you have several computers, only the
  one you're using rings.
- **Screens in a window.** See and control your Android phone from a computer, or a computer from your phone.
- **Touch ID for Android.** Touch your Mac's fingerprint sensor and your Android phone unlocks.
- **AirWeb**, for people who don't have AirBridge. They scan a QR code and swap files with you in their browser.

There are smaller things too, like screen time and battery levels from all your devices in one place, or pressing Space to
peek into a file on Windows and Linux.

Not every system allows everything. [This table](docs/what-works-where.md) shows what works where.

## Languages

| | |
|---|---|
| **International** | English · Deutsch · Français · Español · Русский · 한국어 |
| **Indian** | हिन्दी · বাংলা · தமிழ் · తెలుగు · मराठी · ગુજરાતી · ಕನ್ನಡ |

Pick yours in AirBridge's settings, on any device. AirWeb goes by the browser of whoever opens it, so your visitor reads it in
their own language. Some of these haven't been checked by someone who speaks them yet, so if a sentence sounds odd, tell me.

## Before you install it

I'd rather you hear these from me:

- **iPhone does the least.** iOS pauses apps you leave and doesn't let another device control it. Most of the newer iPhone
  features haven't been tried on a real iPhone yet.
- **I've only run the Linux app in virtual machines**, so a real PC may surprise us both.
- **On Mac and Windows, a call's sound stays on your phone.** On Linux you should be able to talk through the computer,
  but I haven't tested that with real Bluetooth.
- **Nobody outside has checked the security yet.** Remote control on Android needs the accessibility permission, which is a
  powerful one. All the code is here if you want to look first.

If something breaks, [tell me](https://github.com/ShazanZaidii/AirBridge/issues). I don't own every phone and laptop, so
that really helps.

## Privacy

Your devices talk straight to each other. After you pair them once, everything between them is encrypted
([how it works](docs/protocol.md)). The only thing AirBridge asks the internet is whether there's a new version, and you can
switch that off.

On Android, remote control switches itself off while Google Pay, PhonePe, Paytm or BHIM is open.

## Questions

**Does it need internet?** No, just the same Wi-Fi. Some public and guest networks stop devices from seeing each other; a
phone hotspot gets around that.

**Do I have to keep it open?** No, it runs in the background. The iPhone is the exception.

**Where do received files go?** Into Downloads, in a folder called AirBridge Transfers.

**How is it different from KDE Connect, LocalSend or Phone Link?** They're good, and if one of them already does what you
need, stay with it. LocalSend sends files and text. KDE Connect does a lot more and is at its best on Linux. Phone Link is
Windows only. AirBridge is for when you want all of it on every system, plus one mouse across your screens.

**Will it stay free?** Yes. It's open source under the [GNU AGPL v3](LICENSE.md).

## Want to help?

Bug reports, ideas and pull requests are all welcome. [Here's how to build it](docs/building.md), and
[here's the protocol](docs/protocol.md) if you'd like to write an app for something else.

AirBridge is my own project and has nothing to do with Apple. I only mention Apple's features to explain what mine are like.

## A note from me (left unchanged to show how i used to think at that time..)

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
