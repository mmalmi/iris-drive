using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading.Tasks;

namespace IrisDrive.WindowsShell;

public partial class MainWindow
{
    private static readonly HashSet<string> VolatileDaemonStatusKeys = new(StringComparer.Ordinal)
    {
        "updated_at",
        "bytes_recv",
        "bytes_sent",
        "connection_label",
        "packets_recv",
        "packets_sent",
        "ping_ms",
        "srtt_ms",
    };

    private readonly object daemonStatusSignatureLock = new();
    private string? lastStableDaemonStatusSignature;

    private void StartStatusWatcher()
    {
        Directory.CreateDirectory(service.DefaultConfigDirectory);
        statusWatcher = new FileSystemWatcher(service.DefaultConfigDirectory)
        {
            NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
        };
        statusWatcher.Changed += (_, eventArgs) => StatusFileChanged(eventArgs.Name);
        statusWatcher.Created += (_, eventArgs) => StatusFileChanged(eventArgs.Name);
        statusWatcher.Deleted += (_, eventArgs) => StatusFileChanged(eventArgs.Name);
        statusWatcher.Renamed += (_, eventArgs) => StatusFileChanged(eventArgs.Name);
        statusWatcher.EnableRaisingEvents = true;
    }

    private void StatusFileChanged(string? name)
    {
        var refreshProvider = name is "config.toml" or "provider-root.changed";
        if (!refreshProvider && name is not ("daemon-status.json" or "daemon.lock"))
        {
            return;
        }

        if (string.Equals(name, "daemon-status.json", StringComparison.OrdinalIgnoreCase) &&
            IsNoOpDaemonStatusWrite())
        {
            return;
        }

        _ = Dispatcher.InvokeAsync(() => ScheduleStatusRefresh(refreshProvider));
    }

    private bool IsNoOpDaemonStatusWrite()
    {
        var signature = TryReadStableDaemonStatusSignature(
            Path.Combine(service.DefaultConfigDirectory, "daemon-status.json"));
        if (signature is null)
        {
            return false;
        }

        lock (daemonStatusSignatureLock)
        {
            if (string.Equals(lastStableDaemonStatusSignature, signature, StringComparison.Ordinal))
            {
                return true;
            }

            lastStableDaemonStatusSignature = signature;
            return false;
        }
    }

    internal static string? TryReadStableDaemonStatusSignature(string path)
    {
        try
        {
            if (!File.Exists(path))
            {
                return null;
            }

            using var stream = new FileStream(
                path,
                FileMode.Open,
                FileAccess.Read,
                FileShare.ReadWrite | FileShare.Delete);
            var node = JsonNode.Parse(stream);
            return CanonicalStableDaemonStatusSignature(node);
        }
        catch
        {
            return null;
        }
    }

    internal static string? CanonicalStableDaemonStatusSignature(JsonNode? node)
    {
        if (node is null)
        {
            return null;
        }

        var normalized = NormalizeStableDaemonStatusNode(node);
        return normalized?.ToJsonString();
    }

    private static JsonNode? NormalizeStableDaemonStatusNode(JsonNode? node)
    {
        if (node is JsonObject obj)
        {
            var sorted = new JsonObject();
            foreach (var entry in obj.OrderBy(pair => pair.Key, StringComparer.Ordinal))
            {
                if (VolatileDaemonStatusKeys.Contains(entry.Key))
                {
                    continue;
                }

                if (string.Equals(entry.Key, "event", StringComparison.Ordinal) &&
                    entry.Value is JsonValue val &&
                    val.TryGetValue<string>(out var eventName) &&
                    string.Equals(eventName, "heartbeat", StringComparison.Ordinal))
                {
                    continue;
                }

                sorted[entry.Key] = NormalizeStableDaemonStatusNode(entry.Value);
            }

            return sorted;
        }

        if (node is JsonArray array)
        {
            var copy = new JsonArray();
            foreach (var item in array)
            {
                copy.Add(NormalizeStableDaemonStatusNode(item));
            }

            return copy;
        }

        return node?.DeepClone();
    }

    private void ScheduleStatusRefresh(bool refreshProvider)
    {
        refreshPending = true;
        providerRefreshPending |= refreshProvider;
        refreshTimer.Stop();
        refreshTimer.Start();
    }

    private async Task RunPendingRefreshAsync()
    {
        if (refreshing)
        {
            refreshTimer.Start();
            return;
        }

        var refreshProvider = providerRefreshPending;
        refreshPending = false;
        providerRefreshPending = false;
        await RefreshAsync(refreshProvider);
        if (refreshPending)
        {
            refreshTimer.Start();
        }
    }
}
