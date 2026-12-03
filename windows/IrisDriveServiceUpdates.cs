using System.Threading.Tasks;

namespace IrisDrive.WindowsShell;

public sealed partial class IrisDriveService
{
    public Task<IrisDriveUpdateResult> CheckUpdateAsync()
    {
        return Task.Run(() => IrisDriveNativeCore.CheckUpdate(DefaultConfigDirectory, AppVersion));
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
