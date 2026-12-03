using System.Text.Json;

namespace IrisDrive.WindowsShell;

/// The update install step as the core words it. The window only renders it.
public sealed record DesktopUpdateView(
    string Step,
    bool Active,
    bool Busy,
    string Title,
    string Detail,
    double? Progress,
    string PrimaryAction,
    string PrimaryLabel,
    string SecondaryAction,
    string SecondaryLabel,
    bool Quit,
    string DownloadPath)
{
    public static readonly DesktopUpdateView Idle = new(
        "idle",
        false,
        false,
        "",
        "",
        null,
        "install",
        "Install",
        "",
        "",
        false,
        "");

    public bool IsFailed => Step == "failed";

    public bool IsDone => Step == "updated" || Step == "up_to_date";

    public static DesktopUpdateView FromJson(string json)
    {
        using var document = JsonDocument.Parse(string.IsNullOrWhiteSpace(json) ? "{}" : json);
        var root = document.RootElement;
        if (root.ValueKind != JsonValueKind.Object)
        {
            return Idle;
        }
        return new(
            String(root, "step") ?? "idle",
            Flag(root, "active"),
            Flag(root, "busy"),
            String(root, "title") ?? "",
            String(root, "detail") ?? "",
            root.TryGetProperty("progress", out var progress) && progress.ValueKind == JsonValueKind.Number
                ? progress.GetDouble()
                : null,
            String(root, "primaryAction") ?? "",
            String(root, "primaryLabel") ?? "",
            String(root, "secondaryAction") ?? "",
            String(root, "secondaryLabel") ?? "",
            Flag(root, "quit"),
            String(root, "downloadPath") ?? "");
    }

    private static string? String(JsonElement root, string name) =>
        root.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;

    private static bool Flag(JsonElement root, string name) =>
        root.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.True;
}
