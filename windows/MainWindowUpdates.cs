using System;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Threading;

namespace IrisDrive.WindowsShell;

public partial class MainWindow
{
    private DesktopUpdateView updateView = DesktopUpdateView.Idle;
    private DispatcherTimer? updateProgressTimer;
    private bool updatePollingInFlight;
    private bool updateQuitRequested;

    private bool UpdateInstalling => updateView.Busy;

    private void StopUpdateWatch()
    {
        if (updateWatch != 0)
        {
            IrisDriveNativeCore.StopWatchingUpdates(updateWatch);
            updateWatch = 0;
        }
        updateChecking = false;
        if (!updateAvailable)
        {
            updateStatus = "";
        }
    }

    private void StartUpdateWatch()
    {
        if (updateWatch != 0)
        {
            return;
        }
        updateWatch = service.WatchUpdates((token, result) =>
            Dispatcher.InvokeAsync(() => ApplyUpdate(token, result)));
        updateChecking = updateWatch != 0 && AutoCheckUpdatesCheckBox.IsChecked != true;
        updateStatus = updateWatch == 0 ? "Couldn't start checking for updates." : "Listening for updates…";
        RenderUpdateState();
    }

    private void ApplyUpdate(ulong token, IrisDriveUpdateResult result)
    {
        if (token != updateWatch)
        {
            return;
        }
        if (!result.Verified || !string.IsNullOrWhiteSpace(result.Error))
        {
            updateStatus = string.IsNullOrWhiteSpace(result.Error) ? "Couldn't verify the update." : result.Error;
            RenderUpdateState();
            return;
        }
        if (AutoCheckUpdatesCheckBox.IsChecked != true)
        {
            StopUpdateWatch();
        }
        latestUpdate = result;
        updateAvailable = result.Available;
        updateStatus = result.Available ? $"Update {result.Tag} available" : "Up to date";
        RenderUpdateState();
        if (AutoInstallUpdatesCheckBox.IsChecked == true && CanInstallUpdate)
        {
            _ = PerformUpdateActionAsync("install");
        }
    }

    private Task InstallUpdateAsync()
    {
        if (updateView.Active)
        {
            return PerformUpdateActionAsync(updateView.PrimaryAction);
        }
        return CanInstallUpdate ? PerformUpdateActionAsync("install") : Task.CompletedTask;
    }

    /// Run an install step or fallback in the core, then follow its progress.
    private async Task PerformUpdateActionAsync(string action)
    {
        if (string.IsNullOrWhiteSpace(action))
        {
            return;
        }
        ApplyUpdateView(await service.DesktopUpdateAsync(action));
    }

    private async Task PollUpdateViewAsync()
    {
        if (updatePollingInFlight || !updateView.Busy)
        {
            return;
        }
        updatePollingInFlight = true;
        try
        {
            ApplyUpdateView(await service.DesktopUpdateAsync("view"));
        }
        finally
        {
            updatePollingInFlight = false;
        }
    }

    private void ApplyUpdateView(DesktopUpdateView view)
    {
        updateView = view;
        RenderUpdateState();
        if (view.Busy)
        {
            StartUpdateProgressPolling();
        }
        else
        {
            updateProgressTimer?.Stop();
        }
        if (view.Quit && !updateQuitRequested && !SkipUpdateOpen)
        {
            updateQuitRequested = true;
            updateProgressTimer?.Stop();
            Quit();
        }
    }

    private static bool SkipUpdateOpen =>
        WindowsProfileEnvironment.IsTruthy(Environment.GetEnvironmentVariable("IRIS_DRIVE_UPDATE_SKIP_OPEN"));

    private void StartUpdateProgressPolling()
    {
        updateProgressTimer ??= CreateUpdateProgressTimer();
        if (!updateProgressTimer.IsEnabled)
        {
            updateProgressTimer.Start();
        }
    }

    private DispatcherTimer CreateUpdateProgressTimer()
    {
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
        timer.Tick += async (_, _) => await PollUpdateViewAsync();
        return timer;
    }

    private void RenderUpdateState()
    {
        var view = updateView;
        var active = view.Active;
        var primaryVisible = !view.Busy && !string.IsNullOrEmpty(view.PrimaryAction);
        var secondaryVisible = !string.IsNullOrEmpty(view.SecondaryAction);
        var primaryEnabled = active ? !updateChecking && primaryVisible : CanInstallUpdate;

        UpdateBanner.Visibility = updateAvailable || active ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerIcon.Visibility = !view.IsFailed && !view.IsDone ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerWarnIcon.Visibility = view.IsFailed ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerDoneIcon.Visibility = view.IsDone ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerText.Text = active ? view.Title : UpdateStripeText();
        UpdateBannerText.ToolTip = string.IsNullOrWhiteSpace(view.Detail)
            ? (active ? view.Title : null)
            : view.Detail;
        UpdateStatusText.Text = active ? view.Title : updateStatus;
        UpdateDetailText.Text = active ? view.Detail : "";
        UpdateDetailText.Visibility = active && !string.IsNullOrWhiteSpace(view.Detail)
            ? Visibility.Visible
            : Visibility.Collapsed;
        foreach (var bar in new[] { UpdateBannerProgress, UpdateProgressBar })
        {
            bar.Visibility = view.Busy ? Visibility.Visible : Visibility.Collapsed;
            bar.IsIndeterminate = view.Progress is null;
            bar.Value = (view.Progress ?? 0) * 100;
        }
        UpdateBannerAutoInstallCheckBox.Visibility = active ? Visibility.Collapsed : Visibility.Visible;
        UpdateBannerSecondaryButton.Visibility = secondaryVisible ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerSecondaryText.Text = view.SecondaryLabel;
        UpdateSettingsSecondaryButton.Visibility = secondaryVisible ? Visibility.Visible : Visibility.Collapsed;
        UpdateSettingsSecondaryText.Text = view.SecondaryLabel;
        UpdateBannerInstallButton.Visibility = primaryVisible ? Visibility.Visible : Visibility.Collapsed;
        UpdateBannerInstallIcon.Visibility = active ? Visibility.Collapsed : Visibility.Visible;
        UpdateBannerInstallText.Text = string.IsNullOrEmpty(view.PrimaryLabel) ? "Install" : view.PrimaryLabel;
        InstallUpdateButton.Visibility = primaryVisible ? Visibility.Visible : Visibility.Collapsed;
        InstallUpdateText.Text = active
            ? view.PrimaryLabel
            : "Install Update";
        CheckUpdatesButton.IsEnabled = !UpdateInstalling;
        CheckUpdatesText.Text = updateChecking ? "Cancel Check" : "Check Updates";
        InstallUpdateButton.IsEnabled = primaryEnabled;
        UpdateBannerInstallButton.IsEnabled = primaryEnabled;
        settingsUpdating = true;
        UpdateBannerAutoInstallCheckBox.IsChecked = AutoInstallUpdatesCheckBox.IsChecked;
        settingsUpdating = false;
    }

#if DEBUG
    /// `IRIS_DRIVE_WINDOWS_UPDATE_FIXTURE=<step>[:detail]` starts with an
    /// update offered and this install step shown, worded by the core.
    private void ApplyUpdateFixture()
    {
        var value = Environment.GetEnvironmentVariable("IRIS_DRIVE_WINDOWS_UPDATE_FIXTURE");
        if (string.IsNullOrWhiteSpace(value))
        {
            return;
        }
        var trimmed = value.Trim();
        updateAvailable = trimmed != "updated" && trimmed != "up_to_date";
        latestUpdate = new IrisDriveUpdateResult(
            updateAvailable, service.AppVersion, "0.1.55", "v0.1.55", "iris-drive-v0.1.55-windows-x64-setup.exe",
            "", true, null, null, null, "");
        ApplyUpdateView(service.DesktopUpdate($"preview:{trimmed}"));
    }
#endif

    private bool CanInstallUpdate =>
        updateAvailable &&
        !updateChecking &&
        !UpdateInstalling;

    private string UpdateVersionText =>
        latestUpdate is null || string.IsNullOrWhiteSpace(latestUpdate.Tag)
            ? "update"
            : latestUpdate.Tag;

    private string UpdateStripeText()
    {
        var current = service.AppVersion;
        return string.IsNullOrWhiteSpace(current)
            ? $"Update available: {UpdateVersionText}"
            : $"Update available: {UpdateVersionText} (you're on {current})";
    }
}
