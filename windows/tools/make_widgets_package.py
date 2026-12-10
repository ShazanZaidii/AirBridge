#!/usr/bin/env python3
"""Builds AirBridge/Identity/AirBridge.Widgets.msix: the package identity of AirBridge's Windows 11 widgets.

The Widgets board only takes widgets from apps with package identity. AirBridge.Widgets.exe (the AirBridge.Widgets
project) gets one from this small unsigned "package with external location", registered by AirBridge on Windows 11
22H2 or later when the Windows App Runtime 2 is installed (Phone/WidgetFeed.cs). It names AirBridge.Widgets.exe as the
widget provider (a COM server) and lists the two widgets, Batteries and Screen Time. It is separate from
AirBridge.Identity.msix on purpose: it depends on the Windows App Runtime framework, and a PC without it must keep the
main identity (notifications) working.

Same MSIX layout as make_identity_package.py (stored zip, block map, content types), which it reuses.
"""
import importlib.util
import io
import os
import sys
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("ident", os.path.join(HERE, "make_identity_package.py"))
ident = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ident)

OUT = os.path.join(ident.ROOT, "AirBridge", "Identity", "AirBridge.Widgets.msix")
CLSID = "5B1E3C7A-9D2F-4A6E-8B1C-AE4F2D7C9013"  # Provider.Clsid in AirBridge.Widgets/Provider.cs
RUNTIME = 'Name="Microsoft.WindowsAppRuntime.2" MinVersion="2.7.2.0" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"'


def definition(id_, name, desc, sizes, art):
    caps = "".join(f'<Capability><Size Name="{s}" /></Capability>' for s in sizes)
    return f"""
              <Definition Id="{id_}" DisplayName="{name}" Description="{desc}" AllowMultiple="false">
                <Capabilities>{caps}</Capabilities>
                <ThemeResources>
                  <Icons><Icon Path="Assets\\{art}_Icon.png" /></Icons>
                  <Screenshots><Screenshot Path="Assets\\{art}_Screenshot.png" DisplayAltText="{desc}" /></Screenshots>
                  <DarkMode /><LightMode />
                </ThemeResources>
              </Definition>"""


MANIFEST = f"""<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
  xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10"
  xmlns:com="http://schemas.microsoft.com/appx/manifest/com/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap uap3 uap10 com rescap">
  <Identity Name="AirBridge.Widgets" Publisher="{ident.PUBLISHER}" Version="{ident.version()}" ProcessorArchitecture="neutral" />
  <Properties>
    <DisplayName>AirBridge Widgets</DisplayName>
    <PublisherDisplayName>AirBridge</PublisherDisplayName>
    <Logo>logo.png</Logo>
    <uap10:AllowExternalContent>true</uap10:AllowExternalContent>
  </Properties>
  <Resources>
    <Resource Language="en-us" />
  </Resources>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.22621.0" MaxVersionTested="10.0.26100.0" />
    <PackageDependency {RUNTIME} />
  </Dependencies>
  <Capabilities>
    <rescap:Capability Name="runFullTrust" />
    <rescap:Capability Name="unvirtualizedResources" />
  </Capabilities>
  <Applications>
    <Application Id="Widgets" Executable="AirBridge.Widgets.exe" uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="win32App">
      <uap:VisualElements DisplayName="AirBridge Widgets" Description="AirBridge widgets" BackgroundColor="transparent"
        Square150x150Logo="logo.png" Square44x44Logo="logo.png" AppListEntry="none" />
      <Extensions>
        <com:Extension Category="windows.comServer">
          <com:ComServer>
            <com:ExeServer Executable="AirBridge.Widgets.exe" Arguments="-RegisterProcessAsComServer" DisplayName="AirBridge Widgets">
              <com:Class Id="{CLSID}" DisplayName="AirBridge Widgets" />
            </com:ExeServer>
          </com:ComServer>
        </com:Extension>
        <uap3:Extension Category="windows.appExtension">
          <uap3:AppExtension Name="com.microsoft.windows.widgets" DisplayName="AirBridge" Id="AirBridgeWidgets" PublicFolder="Assets">
            <uap3:Properties>
              <WidgetProvider>
                <ProviderIcons><Icon Path="Assets\\ProviderIcon.png" /></ProviderIcons>
                <Activation><CreateInstance ClassId="{CLSID}" /></Activation>
                <Definitions>{definition("AirBridgeBatteries", "AirBridge Batteries", "Your phone's and your devices' battery", ["small", "medium"], "Batteries")}{definition("AirBridgeScreenTime", "AirBridge Screen Time", "Today's screen time across your devices", ["medium", "large"], "ScreenTime")}
                </Definitions>
              </WidgetProvider>
            </uap3:Properties>
          </uap3:AppExtension>
        </uap3:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>
"""


def build():
    with open(ident.LOGO, "rb") as f:
        logo = f.read()
    payload = [("AppxManifest.xml", MANIFEST.encode("utf-8")), ("logo.png", logo)]
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, data in payload:
            z.writestr(ident.entry(name), data)
        z.writestr(ident.entry("AppxBlockMap.xml"), ident.block_map(payload))
        z.writestr(ident.entry("[Content_Types].xml"), ident.CONTENT_TYPES.encode("utf-8"))
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "wb") as f:
        f.write(buf.getvalue())
    print(f"{OUT}: {len(buf.getvalue())} bytes, version {ident.version()}")


if __name__ == "__main__":
    build()
    sys.exit(0)
