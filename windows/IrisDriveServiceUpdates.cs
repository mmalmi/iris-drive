using System;
using System.Threading.Tasks;

namespace IrisDrive.WindowsShell;

public sealed partial class IrisDriveService
{
    public ulong WatchUpdates(Action<ulong, IrisDriveUpdateResult> receive)
    {
        return IrisDriveNativeCore.WatchUpdates(DefaultConfigDirectory, AppVersion, receive);
    }

    /// Run an update action in the core (view, resume, install, retry or a
    /// fallback such as open_installer) and return what to show.
    public Task<DesktopUpdateView> DesktopUpdateAsync(string action)
    {
        return Task.Run(() =>
            IrisDriveNativeCore.DesktopUpdate(action, DefaultConfigDirectory, AppVersion));
    }

    public DesktopUpdateView DesktopUpdate(string action)
    {
        return IrisDriveNativeCore.DesktopUpdate(action, DefaultConfigDirectory, AppVersion);
    }
}
