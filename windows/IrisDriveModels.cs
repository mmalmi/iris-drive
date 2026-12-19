using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;

namespace IrisDrive.WindowsShell;

public sealed record DriveDestination(string Id, string Title, string Summary, int Badge);
public sealed record SharePresentation(
    string Summary, string Notice, string? Open, string? Add, string? Remove, string? Repair, string Exit);

public sealed class IrisDriveStatusData
{
    public IReadOnlyList<DriveDestination> Navigation { get; init; } = Array.Empty<DriveDestination>();
    public string RawNativeJson { get; init; } = "";
    public bool Initialized { get; init; }
    public string DriveName { get; init; } = "My Drive";
    public string? CurrentAppKeyNpub { get; init; }
    public string? DeviceNpub { get; init; }
    public bool CanAdminProfile { get; init; }
    public bool CanExportRecoveryPhrase { get; init; }
    public string? AuthorizationState { get; init; }
    public string SetupState { get; init; } = "not_configured";
    public string SetupLabel { get; init; } = "Not linked";
    public bool SetupComplete { get; init; }
    public bool AwaitingApproval { get; init; }
    public bool Revoked { get; init; }
    public string PrimaryStatus { get; init; } = "not_setup";
    public string PrimaryStatusLabel { get; init; } = "Ready";
    public string? AppKeyLinkRequestUrl { get; init; }
    public IReadOnlyList<AppKeyLinkRequestRow> AppKeyLinkRequests { get; init; } =
        Array.Empty<AppKeyLinkRequestRow>();
    public int AuthorizedDeviceCount { get; init; }
    public int OnlineDeviceCount { get; init; }
    public string? ConfigDirectory { get; init; }
    public string? CurrentRootCid { get; init; }
    public string ProviderRefreshKey { get; init; } = "";
    public string? SnapshotUrl { get; init; }
    public string? SitesPortalUrl { get; init; }
    public string? CalDavUrl { get; init; }
    public string? LastShareInviteUrl { get; init; }
    public int FileCount { get; init; }
    public long VisibleFileBytes { get; init; }
    public bool LocalNhashResolverEnabled { get; init; } = true;
    public bool LaunchOnStartup { get; init; } = true;
    public IReadOnlyList<DriveRow> Drives { get; init; } = Array.Empty<DriveRow>();
    public IReadOnlyList<PeerRow> Peers { get; init; } = Array.Empty<PeerRow>();
    public IReadOnlyList<BackupTargetRow> BackupTargets { get; init; } =
        Array.Empty<BackupTargetRow>();
    public IReadOnlyList<ShareRow> Shares { get; init; } = Array.Empty<ShareRow>();
    public IReadOnlyList<PendingShareJoinRow> PendingShareJoins { get; init; } =
        Array.Empty<PendingShareJoinRow>();
    // My Drive folders a share can start from.
    public IReadOnlyList<string> ShareableFolders { get; init; } = Array.Empty<string>();
    public IReadOnlyList<string> Relays { get; init; } = Array.Empty<string>();
    public IReadOnlyList<string> BlossomServers { get; init; } = Array.Empty<string>();
    public FipsDiagnostics Fips { get; init; } = FipsDiagnostics.Empty;
    public IReadOnlyList<RelayStatusRow> RelayStatuses { get; init; } =
        Array.Empty<RelayStatusRow>();
    // What each of the profile's devices holds, for the Devices page's Storage section.
    public DeviceStorageReport DeviceStorage { get; init; } = DeviceStorageReport.Empty;

    public static IrisDriveStatusData FromNativeJson(string json)
    {
        using var document = JsonDocument.Parse(json);
        return FromNativeJson(document.RootElement);
    }

    public static IrisDriveStatusData FromNativeJson(JsonElement root)
    {
        var error = String(root, "error");
        if (!string.IsNullOrWhiteSpace(error))
        {
            throw new InvalidOperationException(error);
        }

        JsonElement ui = Object(root, "ui") ?? default;
        var profile = ui.ValueKind == JsonValueKind.Object ? Object(ui, "profile") : null;
        var paths = ui.ValueKind == JsonValueKind.Object ? Object(ui, "paths") : null;
        var setupComplete = ui.ValueKind == JsonValueKind.Object && Bool(ui, "setup_complete");
        var localNhashResolverEnabled =
            ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("local_nhash_resolver_enabled", out var localResolver) ||
            localResolver.ValueKind == JsonValueKind.True;
        var launchOnStartup =
            ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("launch_on_startup", out var launchOnStartupValue) ||
            launchOnStartupValue.ValueKind == JsonValueKind.True;
        const string DefaultSitesPortalUrl =
            "http://sites.npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm.iris.localhost:17321/";
        var sitesPortalUrl =
            EmptyToNull(String(ui, "sites_portal_url")) ??
            (localNhashResolverEnabled ? DefaultSitesPortalUrl : null);

        var backupTargets = NativeBackupRows(ui);
        return new IrisDriveStatusData
        {
            Initialized = profile.HasValue,
            DriveName = NativeDriveName(ui),
            Navigation = ui.GetProperty("navigation").EnumerateArray().Select(page => new DriveDestination(
                page.GetProperty("id").GetString()!,
                page.GetProperty("title").GetString()!,
                page.GetProperty("summary").GetString()!,
                Int(page, "badge"))).ToArray(),
            CurrentAppKeyNpub = profile.HasValue ? String(profile.Value, "current_app_key_npub") : null,
            DeviceNpub = profile.HasValue ? String(profile.Value, "current_app_key_npub") : null,
            CanAdminProfile =
                profile.HasValue && Bool(profile.Value, "can_admin_profile"),
            CanExportRecoveryPhrase =
                profile.HasValue && Bool(profile.Value, "can_export_recovery_phrase"),
            AuthorizationState =
                profile.HasValue ? String(profile.Value, "authorization_state") : null,
            SetupState = String(ui, "setup_state") ?? "not_configured",
            SetupLabel = String(ui, "setup_label") ?? "Not linked",
            SetupComplete = setupComplete,
            AwaitingApproval = Bool(ui, "awaiting_approval"),
            Revoked = Bool(ui, "revoked"),
            PrimaryStatus = String(ui, "primary_status") ?? "not_setup",
            PrimaryStatusLabel = String(ui, "primary_status_label") ?? "Ready",
            AppKeyLinkRequestUrl = profile.HasValue
                ? EmptyToNull(String(profile.Value, "app_key_link_request"))
                : null,
            AppKeyLinkRequests = profile.HasValue
                ? NativeAppKeyLinkRequests(profile.Value)
                : Array.Empty<AppKeyLinkRequestRow>(),
            AuthorizedDeviceCount = Int(ui, "authorized_app_key_count"),
            OnlineDeviceCount = Int(ui, "online_app_key_count"),
            ConfigDirectory = paths.HasValue ? String(paths.Value, "data_dir") : null,
            ProviderRefreshKey = String(ui, "provider_change_key") ?? "",
            SnapshotUrl = EmptyToNull(String(ui, "snapshot_link")),
            SitesPortalUrl = sitesPortalUrl,
            CalDavUrl = EmptyToNull(String(ui, "caldav_url")),
            LastShareInviteUrl = EmptyToNull(String(ui, "last_share_invite")),
            FileCount = Int(ui, "file_count"),
            VisibleFileBytes = Long(ui, "visible_file_bytes"),
            LocalNhashResolverEnabled = localNhashResolverEnabled,
            LaunchOnStartup = launchOnStartup,
            Drives = NativeDriveRows(ui, setupComplete),
            Peers = NativePeerRows(ui),
            BackupTargets = backupTargets,
            Shares = NativeShareRows(ui),
            PendingShareJoins = NativePendingShareJoinRows(ui),
            ShareableFolders = StringArray(ui, "shareable_folders"),
            Relays = StringArray(ui, "relays"),
            BlossomServers = backupTargets
                .Where(target => target.Kind == "blossom")
                .Select(target => target.Target)
                .Where(target => !string.IsNullOrWhiteSpace(target))
                .ToArray(),
            Fips = FipsDiagnostics.FromJson(Object(ui, "fips")),
            RelayStatuses = RelayStatusesFromJson(ui),
            DeviceStorage = DeviceStorageReport.FromJson(Object(ui, "device_storage")),
            RawNativeJson = root.GetRawText(),
        };
    }

    public bool IsAwaitingLinkedApproval =>
        Initialized && AwaitingApproval;

    public bool IsSetupComplete =>
        Initialized && SetupComplete;

    public bool IsRevoked =>
        Initialized && Revoked;

    private static string NativeDriveName(JsonElement ui)
    {
        if (ui.ValueKind == JsonValueKind.Object &&
            ui.TryGetProperty("roots", out var roots) &&
            roots.ValueKind == JsonValueKind.Array)
        {
            foreach (var root in roots.EnumerateArray())
            {
                return String(root, "name") ?? "My Drive";
            }
        }

        return "My Drive";
    }

    /// Each drive with where it is on this PC: its File Explorer folder.
    private static IReadOnlyList<DriveRow> NativeDriveRows(JsonElement ui, bool setupComplete)
    {
        var rows = new List<DriveRow>();
        var place = !setupComplete
            ? "Not ready"
            : WindowsCloudFiles.IsEnabled
                ? WindowsCloudFiles.SyncRootPath
                : "Not in File Explorer";
        if (ui.ValueKind == JsonValueKind.Object &&
            ui.TryGetProperty("roots", out var roots) &&
            roots.ValueKind == JsonValueKind.Array)
        {
            foreach (var root in roots.EnumerateArray())
            {
                rows.Add(new DriveRow(String(root, "name") ?? "My Drive", place));
            }
        }

        if (rows.Count == 0)
        {
            rows.Add(new DriveRow("My Drive", place));
        }

        return rows;
    }

    private static IReadOnlyList<AppKeyLinkRequestRow> NativeAppKeyLinkRequests(JsonElement account)
    {
        if (!account.TryGetProperty("inbound_app_key_link_requests", out var requests) ||
            requests.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<AppKeyLinkRequestRow>();
        }

        var rows = new List<AppKeyLinkRequestRow>();
        foreach (var request in requests.EnumerateArray())
        {
            var device = String(request, "app_key_pubkey") ?? "";
            rows.Add(new AppKeyLinkRequestRow(
                device,
                String(request, "label") ?? "",
                String(request, "request_link") ?? device));
        }

        return rows;
    }

    private static IReadOnlyList<PeerRow> NativePeerRows(JsonElement ui)
    {
        if (ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("app_actors", out var devices) ||
            devices.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<PeerRow>();
        }

        var rows = new List<PeerRow>();
        foreach (var device in devices.EnumerateArray())
        {
            var pubkey = String(device, "pubkey") ?? "";
            var role = String(device, "role") ?? "member";
            var connectionState = String(device, "connection_state") ?? "";
            var actorKind = String(device, "actor_kind") ??
                (role == "recovery" || connectionState == "recovery" ? "recovery_key" : "device");
            var isCurrentDevice = Bool(device, "is_current_app_key");
            var metadata = new List<string>();
            foreach (var value in new[]
            {
                String(device, "role_label"),
                String(device, "state_label"),
                String(device, "detail"),
            })
            {
                if (!string.IsNullOrWhiteSpace(value)
                    && !(isCurrentDevice && string.Equals(value, pubkey, StringComparison.Ordinal)))
                {
                    metadata.Add(value);
                }
            }

            var canManagePeer = !string.IsNullOrWhiteSpace(pubkey);
            rows.Add(new PeerRow(
                pubkey,
                actorKind,
                String(device, "display_label") ?? "",
                role,
                string.Join(" | ", metadata),
                String(device, "connection_label") ?? "",
                Bool(device, "is_online"),
                isCurrentDevice,
                canManagePeer && Bool(device, "can_revoke"),
                canManagePeer && Bool(device, "can_appoint_admin"),
                canManagePeer && Bool(device, "can_demote_admin")));
        }

        return rows;
    }

    private static IReadOnlyList<BackupTargetRow> NativeBackupRows(JsonElement ui)
    {
        if (ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("backups", out var backups) ||
            backups.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<BackupTargetRow>();
        }

        var rows = new List<BackupTargetRow>();
        foreach (var backup in backups.EnumerateArray())
        {
            var title = String(backup, "label") ?? "Backup";
            rows.Add(new BackupTargetRow(
                String(backup, "id") ?? title,
                String(backup, "kind") ?? "backup",
                String(backup, "target") ?? "",
                title,
                String(backup, "detail") ?? "",
                String(backup, "state") ?? ""));
        }

        return rows;
    }

    private static IReadOnlyList<ShareRow> NativeShareRows(JsonElement ui)
    {
        if (ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("shares", out var shares) ||
            shares.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<ShareRow>();
        }

        var rows = new List<ShareRow>();
        foreach (var share in shares.EnumerateArray())
        {
            var row = share.GetProperty("row");
            rows.Add(new ShareRow(
                String(share, "share_id") ?? "",
                String(share, "display_name") ?? "Shared folder",
                Bool(share, "owned"),
                String(share, "location") ?? "",
                String(share, "role") ?? "",
                String(share, "role_label") ?? "",
                String(share, "key_status") ?? "",
                String(share, "key_status_label") ?? "",
                String(share, "write_authorization") ?? "",
                String(share, "write_authorization_label") ?? "",
                Bool(share, "can_write"),
                Bool(share, "can_admin"),
                NullableInt(share, "current_key_epoch"),
                Bool(share, "has_current_key_wrap"),
                Bool(share, "key_unavailable"),
                Bool(share, "repair_needed"),
                Int(share, "missing_key_wrap_count"),
                StringArray(share, "missing_key_wraps"),
                Int(share, "participant_count"),
                Int(share, "app_key_count"),
                NativeShareMemberRows(share),
                NativePendingShareInviteRows(share),
                NativeLinkContributorRows(share),
                new SharePresentation(
                    row.GetProperty("summary").GetString()!,
                    row.GetProperty("notice").GetString()!,
                    String(row, "open"), String(row, "add"), String(row, "remove"), String(row, "repair"),
                    row.GetProperty("exit").GetString()!)));
        }

        return rows;
    }

    private static IReadOnlyList<PendingShareJoinRow> NativePendingShareJoinRows(JsonElement ui)
    {
        if (ui.ValueKind != JsonValueKind.Object ||
            !ui.TryGetProperty("pending_share_joins", out var joins) ||
            joins.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<PendingShareJoinRow>();
        }

        var rows = new List<PendingShareJoinRow>();
        foreach (var join in joins.EnumerateArray())
        {
            rows.Add(new PendingShareJoinRow(
                String(join, "share_id") ?? "",
                String(join, "display_name") ?? "Shared folder",
                String(join, "role_label") ?? ""));
        }

        return rows;
    }

    private static SharePerson? ReadSharePerson(JsonElement row) =>
        row.TryGetProperty("person", out var person) && person.ValueKind == JsonValueKind.Object
            ? new SharePerson(String(person, "avatar_png") ?? "", String(person, "badge") ?? "", Bool(person, "indirect"))
            : null;

    private static IReadOnlyList<ShareMemberRow> NativeShareMemberRows(JsonElement share)
    {
        if (!share.TryGetProperty("members", out var members) ||
            members.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<ShareMemberRow>();
        }

        var rows = new List<ShareMemberRow>();
        foreach (var member in members.EnumerateArray())
        {
            rows.Add(new ShareMemberRow(
                String(member, "profile_id") ?? "",
                String(member, "name") ?? "",
                String(member, "detail") ?? "",
                String(member, "representative_npub_hint") ?? "",
                String(member, "role") ?? "",
                String(member, "role_label") ?? "",
                String(member, "status") ?? "",
                String(member, "status_label") ?? "",
                Int(member, "app_key_count"),
                Bool(member, "can_revoke"),
                Bool(member, "can_change_role"), ReadSharePerson(member)));
        }

        return rows;
    }

    private static IReadOnlyList<LinkContributorRow> NativeLinkContributorRows(JsonElement share)
    {
        if (!share.TryGetProperty("link_contributors", out var list) ||
            list.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<LinkContributorRow>();
        }

        var rows = new List<LinkContributorRow>();
        foreach (var item in list.EnumerateArray())
        {
            rows.Add(new LinkContributorRow(
                String(item, "profile_id") ?? "",
                String(item, "name") ?? String(item, "display_name") ?? "Someone",
                String(item, "representative_npub") ?? ""));
        }

        return rows;
    }

    private static IReadOnlyList<PendingShareInviteRow> NativePendingShareInviteRows(JsonElement share)
    {
        if (!share.TryGetProperty("pending_invites", out var invites) ||
            invites.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<PendingShareInviteRow>();
        }

        var rows = new List<PendingShareInviteRow>();
        foreach (var invite in invites.EnumerateArray())
        {
            rows.Add(new PendingShareInviteRow(
                String(invite, "representative_npub_hint") ?? "",
                String(invite, "display_name") ?? "",
                String(invite, "role") ?? "",
                String(invite, "role_label") ?? "",
                String(invite, "status") ?? "",
                String(invite, "status_label") ?? "", ReadSharePerson(invite)));
        }

        return rows;
    }

    private static string? EmptyToNull(string? value)
    {
        return string.IsNullOrWhiteSpace(value) ? null : value;
    }

    private static IReadOnlyList<string> StringArray(JsonElement root, string name)
    {
        if (root.ValueKind != JsonValueKind.Object ||
            !root.TryGetProperty(name, out var array) ||
            array.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<string>();
        }

        var values = new List<string>();
        foreach (var item in array.EnumerateArray())
        {
            if (item.ValueKind == JsonValueKind.String)
            {
                values.Add(item.GetString() ?? "");
            }
        }

        return values;
    }

    private static IReadOnlyList<RelayStatusRow> RelayStatusesFromJson(JsonElement network)
    {
        var rows = new List<RelayStatusRow>();
        if (network.ValueKind != JsonValueKind.Object ||
            !network.TryGetProperty("relay_statuses", out var statuses) ||
            statuses.ValueKind != JsonValueKind.Array)
        {
            return rows;
        }

        foreach (var status in statuses.EnumerateArray())
        {
            var url = String(status, "url");
            if (!string.IsNullOrWhiteSpace(url))
            {
                rows.Add(new RelayStatusRow(
                    url,
                    String(status, "status") ?? "unknown",
                    String(status, "status_label") ?? "",
                    String(status, "health") ?? "unknown"));
            }
        }

        return rows;
    }

    private static JsonElement? Object(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.Object
            ? value
            : null;
    }

    private static string? String(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;
    }

    private static int Int(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.Number &&
            value.TryGetInt32(out var result)
            ? result
            : 0;
    }

    private static int? NullableInt(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.Number &&
            value.TryGetInt32(out var result)
            ? result
            : null;
    }

    private static long Long(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.Number &&
            value.TryGetInt64(out var result)
            ? result
            : 0;
    }

    private static bool Bool(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.True;
    }

    public static string ShortText(string value)
    {
        if (value.Length <= 32)
        {
            return value;
        }

        return $"{value[..14]}...{value[^10..]}";
    }

}

public sealed record DriveRow(string Name, string Path);

public sealed record BackupTargetRow(
    string Id,
    string Kind,
    string Target,
    string Title,
    string Subtitle,
    string State);

public sealed record ShareRow(
    string ShareId,
    string DisplayName,
    // This profile shared the folder (rather than joined it).
    bool Owned,
    // Where it is in My Drive on this PC; empty when it is not in My Drive.
    string Location,
    string Role,
    string RoleLabel,
    string KeyStatus,
    string KeyStatusLabel,
    string WriteAuthorization,
    string WriteAuthorizationLabel,
    bool CanWrite,
    bool CanAdmin,
    int? CurrentKeyEpoch,
    bool HasCurrentKeyWrap,
    bool KeyUnavailable,
    bool RepairNeeded,
    int MissingKeyWrapCount,
    IReadOnlyList<string> MissingKeyWraps,
    int ParticipantCount,
    int AppKeyCount,
    IReadOnlyList<ShareMemberRow> Members,
    IReadOnlyList<PendingShareInviteRow> PendingInvites,
    IReadOnlyList<LinkContributorRow> LinkContributors,
    SharePresentation Row);

public sealed record LinkContributorRow(string ProfileId, string Name, string RepresentativeNpub);

/// A folder this PC asked to join from a link, still waiting to be let in.
public sealed record PendingShareJoinRow(string ShareId, string DisplayName, string RoleLabel);

public sealed record SharePerson(string AvatarPng, string Badge, bool Indirect);

public sealed record PendingShareInviteRow(
    string RepresentativeNpubHint,
    string DisplayName,
    string Role,
    string RoleLabel,
    string Status,
    string StatusLabel,
    SharePerson? Person = null);

public sealed record ShareMemberRow(
    string ProfileId,
    string Name,
    string Detail,
    string RepresentativeNpubHint,
    string Role,
    string RoleLabel,
    string Status,
    string StatusLabel,
    int AppKeyCount,
    bool CanRevoke,
    bool CanChangeRole,
    SharePerson? Person = null);

public sealed record FipsDiagnostics(
    bool Enabled,
    bool Running,
    bool Fresh,
    string State,
    string StateLabel,
    string? EndpointNpub,
    string? DiscoveryScope,
    string RosterLabel,
    int RosterPeerCount,
    int RosterOnlineDeviceCount,
    int RosterDirectDeviceCount,
    int OnlineDeviceCount,
    int DirectDeviceCount,
    int MeshDeviceCount,
    int OtherPeerCount,
    IReadOnlyList<FipsPeerDiagnostic> Peers,
    string? Error)
{
    public static FipsDiagnostics Empty { get; } =
        new(
            false,
            false,
            false,
            "paused",
            "Paused",
            null,
            null,
            "0/0 online",
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            Array.Empty<FipsPeerDiagnostic>(),
            null);

    public static FipsDiagnostics FromJson(JsonElement? fips)
    {
        if (!fips.HasValue)
        {
            return Empty;
        }

        var value = fips.Value;
        return new FipsDiagnostics(
            Bool(value, "enabled"),
            Bool(value, "running"),
            Bool(value, "fresh"),
            String(value, "state") ?? "paused",
            String(value, "state_label") ?? "Paused",
            String(value, "endpoint_npub"),
            String(value, "discovery_scope"),
            String(value, "roster_label") ?? "0/0 online",
            Int(value, "roster_peer_count"),
            Int(value, "roster_online_device_count"),
            Int(value, "roster_direct_device_count"),
            Int(value, "online_device_count"),
            Int(value, "direct_device_count"),
            Int(value, "mesh_device_count"),
            Int(value, "other_peer_count"),
            PeerDiagnostics(value),
            String(value, "error"));
    }

    private static IReadOnlyList<FipsPeerDiagnostic> PeerDiagnostics(JsonElement fips)
    {
        if (!fips.TryGetProperty("peer_statuses", out var peers) ||
            peers.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<FipsPeerDiagnostic>();
        }

        var rows = new List<FipsPeerDiagnostic>();
        foreach (var peer in peers.EnumerateArray())
        {
            var displayName = String(peer, "display_name") ?? "Peer";
            var label = String(peer, "connection_label") ?? "";
            rows.Add(new FipsPeerDiagnostic(displayName, label));
        }
        return rows;
    }

    private static string? String(JsonElement root, string name)
    {
        return root.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;
    }

    private static int Int(JsonElement root, string name)
    {
        return root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.Number &&
            value.TryGetInt32(out var result)
            ? result
            : 0;
    }

    private static bool Bool(JsonElement root, string name)
    {
        return root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.True;
    }
}

public sealed record FipsPeerDiagnostic(string DisplayName, string Subtitle);

public sealed record RelayStatusRow(
    string Url,
    string Status,
    string StatusLabel,
    string Health);

public sealed record RecoverySecretExport(
    bool CanExport,
    string RecoveryPhrase,
    IReadOnlyList<string> Words,
    string SecretKey,
    string Error)
{
    public static RecoverySecretExport FromJson(string json)
    {
        using var document = JsonDocument.Parse(json);
        var root = document.RootElement;
        return new RecoverySecretExport(
            Bool(root, "can_export"),
            String(root, "recovery_phrase") ?? "",
            StringArray(root, "words"),
            String(root, "secret_key") ?? "",
            String(root, "error") ?? "");
    }

    private static string? String(JsonElement root, string name)
    {
        if (root.ValueKind != JsonValueKind.Object ||
            !root.TryGetProperty(name, out var value) ||
            value.ValueKind != JsonValueKind.String)
        {
            return null;
        }

        return value.GetString();
    }

    private static bool Bool(JsonElement root, string name) =>
        root.ValueKind == JsonValueKind.Object &&
        root.TryGetProperty(name, out var value) &&
        value.ValueKind is JsonValueKind.True or JsonValueKind.False &&
        value.GetBoolean();

    private static IReadOnlyList<string> StringArray(JsonElement root, string name)
    {
        if (root.ValueKind != JsonValueKind.Object ||
            !root.TryGetProperty(name, out var value) ||
            value.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<string>();
        }

        var items = new List<string>();
        foreach (var item in value.EnumerateArray())
        {
            if (item.ValueKind == JsonValueKind.String)
            {
                items.Add(item.GetString() ?? "");
            }
        }

        return items;
    }
}

public sealed record GeneratedRecoveryKey(
    IReadOnlyList<string> Words,
    string RecoveryPubkey,
    string Error)
{
    public static GeneratedRecoveryKey FromJson(string json)
    {
        using var document = JsonDocument.Parse(json);
        var root = document.RootElement;
        return new GeneratedRecoveryKey(
            StringArray(root, "words"),
            String(root, "recovery_pubkey") ?? "",
            String(root, "error") ?? "");
    }

    private static string? String(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.String
                ? value.GetString()
                : null;
    }

    private static IReadOnlyList<string> StringArray(JsonElement root, string name)
    {
        if (root.ValueKind != JsonValueKind.Object ||
            !root.TryGetProperty(name, out var value) ||
            value.ValueKind != JsonValueKind.Array)
        {
            return Array.Empty<string>();
        }

        var items = new List<string>();
        foreach (var item in value.EnumerateArray())
        {
            if (item.ValueKind == JsonValueKind.String)
            {
                items.Add(item.GetString() ?? "");
            }
        }

        return items;
    }
}

public sealed record IrisDriveUpdateResult(
    bool Available,
    string CurrentVersion,
    string LatestVersion,
    string Tag,
    string Asset,
    string Source,
    bool Verified,
    string? Path,
    string? RootCid,
    string? ReleaseCid,
    string Error)
{
    public static IrisDriveUpdateResult ErrorResult(string error)
    {
        return new IrisDriveUpdateResult(
            false,
            "",
            "",
            "",
            "",
            "",
            false,
            null,
            null,
            null,
            error);
    }

    public static IrisDriveUpdateResult FromJson(string json)
    {
        using var document = JsonDocument.Parse(string.IsNullOrWhiteSpace(json) ? "{}" : json);
        var root = document.RootElement;
        return new IrisDriveUpdateResult(
            Bool(root, "available"),
            String(root, "current_version") ?? "",
            String(root, "latest_version") ?? "",
            String(root, "tag") ?? "",
            String(root, "asset") ?? "",
            String(root, "source") ?? "",
            Bool(root, "verified"),
            String(root, "path"),
            String(root, "root_cid"),
            String(root, "release_cid"),
            String(root, "error") ?? "");
    }

    private static string? String(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind == JsonValueKind.String
                ? value.GetString()
                : null;
    }

    private static bool Bool(JsonElement root, string name)
    {
        return root.ValueKind == JsonValueKind.Object &&
            root.TryGetProperty(name, out var value) &&
            value.ValueKind is JsonValueKind.True or JsonValueKind.False &&
            value.GetBoolean();
    }
}

public sealed record AppKeyLinkRequestRow(
    string DeviceNpub,
    string Label,
    string RequestUrl);

public sealed record PeerRow(
    string DeviceNpub,
    string ActorKind,
    string Title,
    string Role,
    string Subtitle,
    string State,
    bool IsOnline,
    bool IsCurrentDevice,
    bool CanRevoke,
    bool CanAppointAdmin,
    bool CanDemoteAdmin)
{
    public bool IsDeviceActor => ActorKind == "device";
}
