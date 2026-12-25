using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using AirBridge.Net;
using Windows.Devices.Bluetooth;
using Windows.Devices.Bluetooth.GenericAttributeProfile;
using Windows.Devices.Enumeration;

namespace AirBridge.Phone
{
    /// <summary>
    /// Paired iPhones over Bluetooth (docs/protocol.md 17): a tiny service the iPhone's AirBridge stays subscribed to, so
    /// this PC can wake it when something was copied here; and, on the same connection and only when switched on, the
    /// iPhone's own notifications and calls (17.1), shown like an Android phone's. Runs only while an iPhone is paired with
    /// AirBridge. Everything here may fail (no Bluetooth, an old adapter): then it is simply off.
    /// </summary>
    public static class IPhoneLink
    {
        private static readonly Guid ServiceId = new("a17b0017-6e0b-4b52-9c1e-5d2a61b0e001");
        private static readonly Guid HostId = new("a17b0017-6e0b-4b52-9c1e-5d2a61b0e002");
        private static readonly Guid PhoneId = new("a17b0017-6e0b-4b52-9c1e-5d2a61b0e003");
        private static readonly Guid WakeId = new("a17b0017-6e0b-4b52-9c1e-5d2a61b0e004");

        private sealed class Phone
        {
            public required string Id;
            public required string Device;
            public Ancs Ancs = new();
            public BluetoothLEDevice? Le;
            public GattCharacteristic? Control, Data, Source;
            public readonly SemaphoreSlim Writing = new(1, 1);
        }

        private static readonly object Gate = new();
        private static PeerService? _peers;
        private static GattServiceProvider? _provider;
        private static GattLocalCharacteristic? _wake;
        private static bool _starting;
        private static DateTime _notBefore;
        private static byte _count;
        private static DateTime _lastWake;
        private static readonly Dictionary<string, string> Held = new();   // iPhone → its newest clip, as JSON
        private static readonly Dictionary<string, Phone> Phones = new();  // Bluetooth device id → iPhone
        private static HashSet<string> _live = new();
        private static Timer? _retry;

        public static byte[] Tag(string id) => SHA256.HashData(Encoding.UTF8.GetBytes("airbridge-wake|" + id)).Take(16).ToArray();
        /// <summary>The iPhone's Bluetooth side as a device of its own: its Wi-Fi session comes and goes with the app.</summary>
        private static string Alias(string id) => id + "/bt";

        private static List<PairedPeerView> IPhones() => _peers?.PairedPeers().Where(p => p.Plat == "ios").ToList() ?? new();

        public static void Start(PeerService peers)
        {
            _peers = peers;
            peers.StateChanged += () => Task.Run(PeersChanged);
            PhoneSettings.Changed += () => Task.Run(SettingsChanged);
            // Bluetooth may be switched on later.
            _retry = new Timer(_ => _ = Offer(), null, TimeSpan.FromSeconds(5), TimeSpan.FromMinutes(1));
        }

        private static void PeersChanged()
        {
            var now = IPhones().Where(p => p.Connected).Select(p => p.Id).ToHashSet();
            List<(string id, string json)> give = new();
            lock (Gate)
            {
                foreach (var id in now.Except(_live)) if (Held.Remove(id, out var j)) give.Add((id, j));
                _live = now;
            }
            foreach (var (id, j) in give) PeerBus.Send(id, JsonNode.Parse(j)!.AsObject());
            _ = Offer();
        }

        /// <summary>Text was copied here: an iPhone that isn't connected is woken to collect it. Only the last copy counts.</summary>
        public static void HoldClip(string json)
        {
            var asleep = IPhones().Where(p => !p.Connected && _peers?.ClipboardOn(p.Id) == true).Select(p => p.Id).ToList();
            if (asleep.Count == 0) return;
            lock (Gate)
            {
                foreach (var id in asleep) Held[id] = json;
                // iOS gives each wake a few seconds: the one just sent collects this copy too.
                if (_wake == null || DateTime.UtcNow - _lastWake < TimeSpan.FromSeconds(5)) return;
                _lastWake = DateTime.UtcNow;
                _count++;
            }
            _ = Notify();
        }

        private static async Task Notify()
        {
            try { if (_wake is { SubscribedClients.Count: > 0 } w) await w.NotifyValueAsync(new[] { _count }.AsBuffer()); }
            catch (Exception ex) { Log.Warn($"Waking an iPhone: {ex.Message}"); }
        }

        // ---------------------------------------------------------------- the service iPhones subscribe to

        private static async Task Offer()
        {
            lock (Gate)
            {
                if (_provider != null || _starting || _peers == null || DateTime.UtcNow < _notBefore) return;
                _starting = true;
            }
            try
            {
                if (IPhones().Count == 0) return;
                var adapter = await BluetoothAdapter.GetDefaultAsync();
                if (adapter is not { IsPeripheralRoleSupported: true }) { _notBefore = DateTime.UtcNow.AddMinutes(10); return; }
                var made = await GattServiceProvider.CreateAsync(ServiceId);
                if (made.Error != BluetoothError.Success) { _notBefore = DateTime.UtcNow.AddMinutes(2); return; }
                var service = made.ServiceProvider.Service;
                await service.CreateCharacteristicAsync(HostId, new GattLocalCharacteristicParameters
                {
                    CharacteristicProperties = GattCharacteristicProperties.Read,
                    StaticValue = Tag(_peers!.Identity.Id).AsBuffer(),
                    ReadProtectionLevel = GattProtectionLevel.Plain,
                });
                var phone = await service.CreateCharacteristicAsync(PhoneId, new GattLocalCharacteristicParameters
                {
                    CharacteristicProperties = GattCharacteristicProperties.Write, WriteProtectionLevel = GattProtectionLevel.Plain,
                });
                var wake = await service.CreateCharacteristicAsync(WakeId, new GattLocalCharacteristicParameters
                {
                    CharacteristicProperties = GattCharacteristicProperties.Notify, ReadProtectionLevel = GattProtectionLevel.Plain,
                });
                if (phone.Characteristic == null || wake.Characteristic == null) return;
                phone.Characteristic.WriteRequested += OnPhone;
                made.ServiceProvider.StartAdvertising(new GattServiceProviderAdvertisingParameters { IsConnectable = true, IsDiscoverable = true });
                lock (Gate) { _provider = made.ServiceProvider; _wake = wake.Characteristic; }
                Log.Info("Paired iPhones can be woken over Bluetooth");
            }
            catch (Exception ex)
            {
                _notBefore = DateTime.UtcNow.AddMinutes(10);
                Log.Info($"Waking iPhones is off: {ex.Message}");
            }
            finally { lock (Gate) _starting = false; }
        }

        /// <summary>An iPhone says who it is.</summary>
        private static async void OnPhone(GattLocalCharacteristic c, GattWriteRequestedEventArgs e)
        {
            var deferral = e.GetDeferral();
            try
            {
                var request = await e.GetRequestAsync();
                if (request == null) return;
                byte[] tag = request.Value.ToArray();
                if (request.Option == GattWriteOption.WriteWithResponse) request.Respond();
                var peer = IPhones().FirstOrDefault(p => Tag(p.Id).SequenceEqual(tag));
                if (peer == null) return;
                string device = e.Session.DeviceId.Id;
                Phone p;
                lock (Gate) Phones[device] = p = Phones.GetValueOrDefault(device) is { } known && known.Id == peer.Id ? known : new Phone { Id = peer.Id, Device = device };
                if (PhoneSettings.IPhoneAlerts) await Read(p);
            }
            catch (Exception ex) { Log.Warn($"iPhone link: {ex.Message}"); }
            finally { deferral.Complete(); }
        }

        // ---------------------------------------------------------------- its notifications and calls (17.1)

        private static void SettingsChanged()
        {
            List<Phone> all;
            lock (Gate) all = Phones.Values.ToList();
            foreach (var p in all) if (PhoneSettings.IPhoneAlerts) _ = Read(p); else Forget(p);
        }

        private static async Task Read(Phone p)
        {
            await p.Writing.WaitAsync();
            try
            {
                if (p.Control != null) return;
                var le = await BluetoothLEDevice.FromIdAsync(p.Device);
                if (le == null) return;
                // iOS offers its notifications only to a paired computer; it asks its user itself.
                if (!le.DeviceInformation.Pairing.IsPaired)
                {
                    var custom = le.DeviceInformation.Pairing.Custom;
                    custom.PairingRequested += (_, a) => a.Accept();
                    var r = await custom.PairAsync(DevicePairingKinds.ConfirmOnly | DevicePairingKinds.ConfirmPinMatch);
                    if (r.Status is not (DevicePairingResultStatus.Paired or DevicePairingResultStatus.AlreadyPaired))
                    {
                        Log.Info($"iPhone notifications: not paired ({r.Status})");
                        le.Dispose();
                        return;
                    }
                }
                GattDeviceService? service = null;
                for (int i = 0; i < 10 && service == null; i++)
                {
                    var found = await le.GetGattServicesForUuidAsync(Ancs.Service, BluetoothCacheMode.Uncached);
                    service = found.Services.FirstOrDefault();
                    if (service == null) await Task.Delay(1000);
                }
                async Task<GattCharacteristic?> Get(Guid id) => service == null ? null
                    : (await service.GetCharacteristicsForUuidAsync(id, BluetoothCacheMode.Uncached)).Characteristics.FirstOrDefault();
                var (control, data, source) = (await Get(Ancs.ControlPoint), await Get(Ancs.DataSource), await Get(Ancs.NotificationSource));
                if (control == null || data == null || source == null)
                {
                    Log.Info("iPhone notifications: the iPhone doesn't offer them to this PC");
                    le.Dispose();
                    return;
                }
                p.Ancs = new Ancs();
                (p.Le, p.Control, p.Data, p.Source) = (le, control, data, source);
                string name = IPhones().FirstOrDefault(x => x.Id == p.Id)?.Name ?? "iPhone";
                PeerBus.SetLocal(new PeerInfo(Alias(p.Id), name, "ios", new HashSet<string> { PhoneCaps.NotifSource, PhoneCaps.CallSource }), m => { Pass(p, With(p, a => a.Command(m))); return true; });
                foreach (var m in Ancs.Hello()) PhoneNotifHub.OnMessage(Alias(p.Id), m);
                le.ConnectionStatusChanged += (d, _) => { if (d.ConnectionStatus == BluetoothConnectionStatus.Disconnected) Forget(p); };
                // Answers first: one must never come before someone listens for it.
                data.ValueChanged += (_, v) => Pass(p, With(p, a => a.Data(v.CharacteristicValue.ToArray(), DateTimeOffset.Now)));
                await data.WriteClientCharacteristicConfigurationDescriptorAsync(GattClientCharacteristicConfigurationDescriptorValue.Notify);
                source.ValueChanged += (_, v) => Pass(p, With(p, a => a.Source(v.CharacteristicValue.ToArray())));
                await source.WriteClientCharacteristicConfigurationDescriptorAsync(GattClientCharacteristicConfigurationDescriptorValue.Notify);
                Log.Info($"Showing {name}'s notifications and calls");
            }
            catch (Exception ex) { Log.Warn($"iPhone notifications: {ex.Message}"); }
            finally { p.Writing.Release(); }
        }

        private static List<Ancs.Out> With(Phone p, Func<Ancs, List<Ancs.Out>> f) { lock (p.Ancs) return f(p.Ancs); }

        private static void Pass(Phone p, List<Ancs.Out> outs)
        {
            foreach (var o in outs)
            {
                if (o.Message != null) PhoneNotifHub.OnMessage(Alias(p.Id), o.Message);
                if (o.Write != null) _ = Write(p, o.Write);
            }
        }

        private static async Task Write(Phone p, byte[] b)
        {
            await p.Writing.WaitAsync();
            bool ok = false;
            try { ok = p.Control != null && await p.Control.WriteValueAsync(b.AsBuffer(), GattWriteOption.WriteWithResponse) == GattCommunicationStatus.Success; }
            catch (Exception ex) { Log.Info($"iPhone notifications: {ex.Message}"); } // that notification is gone
            finally { p.Writing.Release(); }
            // A refused question must not hold up the next one; a refused button press has nothing after it.
            if (!ok && b[0] != 2 && p.Control != null) Pass(p, With(p, a => a.Refused()));
        }

        private static void Forget(Phone p)
        {
            var le = p.Le;
            (p.Le, p.Control, p.Data, p.Source) = (null, null, null, null);
            if (le == null) return;
            PhoneNotifHub.OnMessage(Alias(p.Id), new JsonObject { ["t"] = "notif_reset" });
            PeerBus.RemoveLocal(Alias(p.Id));
            PhoneNotifHub.Refresh();
            try { le.Dispose(); } catch { }
        }
    }
}
