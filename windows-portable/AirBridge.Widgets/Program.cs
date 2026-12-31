using System.Runtime.InteropServices;
using AirBridge.Widgets;

// The Widgets board starts this program (com:ExeServer in the identity package) and asks the class registered here for
// the widget provider. It stays while widgets are pinned, and leaves a little after the last one is removed.
[DllImport("ole32.dll")]
static extern int CoRegisterClassObject([MarshalAs(UnmanagedType.LPStruct)] Guid rclsid, [MarshalAs(UnmanagedType.IUnknown)] object pUnk, uint dwClsContext, uint flags, out uint lpdwRegister);
[DllImport("ole32.dll")]
static extern int CoRevokeClassObject(uint dwRegister);

WinRT.ComWrappersSupport.InitializeComWrappers();
var factory = new WidgetProviderFactory<Provider>();
const uint ClsctxLocalServer = 0x4, RegclsMultipleUse = 0x1;
Marshal.ThrowExceptionForHR(CoRegisterClassObject(Provider.Clsid, factory, ClsctxLocalServer, RegclsMultipleUse, out uint cookie));
try
{
    Provider.Done.WaitOne();
}
finally
{
    CoRevokeClassObject(cookie);
    GC.KeepAlive(factory);
}
