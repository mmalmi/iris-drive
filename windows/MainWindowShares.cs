using System;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using WpfBrush = System.Windows.Media.Brush;
using WpfButton = System.Windows.Controls.Button;
using WpfClipboard = System.Windows.Clipboard;
using WpfComboBox = System.Windows.Controls.ComboBox;
using WpfHorizontalAlignment = System.Windows.HorizontalAlignment;
using WpfOrientation = System.Windows.Controls.Orientation;
using WpfRadioButton = System.Windows.Controls.RadioButton;

namespace IrisDrive.WindowsShell;

public partial class MainWindow
{
    private static readonly string[] ShareRoles = ["reader", "editor", "admin"];

    private enum ContentLinkDialogChoice
    {
        Cancel,
        Open,
        Save,
    }

    private enum SharePage { List, Create, Join, People }
    private SharePage sharePage;
    private string? selectedShareId;

    private void NewShare_Click(object sender, RoutedEventArgs e) => ShowSharePage(SharePage.Create);
    private void JoinShare_Click(object sender, RoutedEventArgs e) => ShowSharePage(SharePage.Join);
    private void BackToShares_Click(object sender, RoutedEventArgs e) => ShowSharePage(SharePage.List);

    private void ShowSharePage(SharePage page, string? id = null)
    {
        selectedShareId = id;
        sharePage = page;
        ShowSharesNotice("");
        if (currentStatus is { } status) RenderShares(status);
        if (page == SharePage.Create) ShareSourceBox.Focus();
        if (page == SharePage.Join) ShareInviteBox.Focus();
    }

    private void RenderShares(IrisDriveStatusData status)
    {
        var selected = status.Shares.FirstOrDefault(share => share.ShareId == selectedShareId);
        if (sharePage == SharePage.People && selected == null) sharePage = SharePage.List;
        BackToShares.Visibility = sharePage == SharePage.List ? Visibility.Collapsed : Visibility.Visible;
        ShareListActions.Visibility = sharePage == SharePage.List ? Visibility.Visible : Visibility.Collapsed;
        NewShareForm.Visibility = sharePage == SharePage.Create ? Visibility.Visible : Visibility.Collapsed;
        JoinShareForm.Visibility = sharePage == SharePage.Join ? Visibility.Visible : Visibility.Collapsed;
        SharesList.Visibility = sharePage is SharePage.List or SharePage.People ? Visibility.Visible : Visibility.Collapsed;
        SharesList.Items.Clear();
        if (sharePage == SharePage.People && selected != null)
        {
            SharesList.Items.Add(ShareListRow(selected, true));
            return;
        }
        if (sharePage != SharePage.List) return;
        foreach (var join in status.PendingShareJoins)
        {
            SharesList.Items.Add(PendingShareJoinListRow(join));
        }

        foreach (var share in status.Shares)
        {
            SharesList.Items.Add(ShareListRow(share));
        }

        if (SharesList.Items.Count == 0)
        {
            SharesList.Items.Add(Row("No shared folders", "", ""));
        }
    }

    /// Share actions report here: the Drive page notice is not visible from Shares.
    private void ShowSharesNotice(string text)
    {
        SharesNotice.Text = text;
        SharesNotice.Visibility = string.IsNullOrWhiteSpace(text)
            ? Visibility.Collapsed
            : Visibility.Visible;
    }

    private Border ShareListRow(ShareRow share, bool details = false)
    {
        var titleBlock = new TextBlock
        {
            Text = ShareName(share),
            FontWeight = FontWeights.SemiBold,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        var stack = new StackPanel { Orientation = WpfOrientation.Vertical };
        stack.Children.Add(titleBlock);
        stack.Children.Add(ShareDetail(share.Row.Summary));
        if (!string.IsNullOrWhiteSpace(share.Row.Notice))
        {
            stack.Children.Add(ShareDetail(share.Row.Notice));
        }

        if (details)
        {
            stack.Children.Add(new TextBlock { Text = "People and access", Margin = new Thickness(0, 12, 0, 0) });
            foreach (var member in share.Members) stack.Children.Add(ShareMemberRow(share, member));
            foreach (var invite in share.PendingInvites) stack.Children.Add(PendingShareInviteText(invite));
        }

        var actions = new StackPanel
        {
            Orientation = WpfOrientation.Horizontal,
            HorizontalAlignment = WpfHorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Top,
        };

        if (share.Row.Add is { } addTitle)
        {
            var shortcut = ShareActionButton(addTitle, share.ShareId);
            shortcut.Click += AddShareShortcut_Click;
            actions.Children.Add(shortcut);
        }
        else if (share.Row.Open is { } openTitle)
        {
            var open = ShareActionButton(openTitle, share.Location);
            open.Click += OpenShare_Click;
            actions.Children.Add(open);
        }

        if (share.CanAdmin)
        {
            var shareByLink = new WpfButton
            {
                Content = "Share",
                Tag = share,
                Margin = new Thickness(8, 0, 0, 0),
            };
            shareByLink.Click += ShowInviteShareMember_Click;
            actions.Children.Add(shareByLink);
        }

        if (share.Row.Repair is { } repairTitle)
        {
            var repair = ShareActionButton(repairTitle, share.ShareId);
            repair.Click += RepairShare_Click;
            actions.Children.Add(repair);
        }

        if (details)
        {
            actions.Children.Add(ShareMoreButton(share));
        }
        else
        {
            var people = ShareActionButton("People", share.ShareId);
            people.Click += (_, _) => ShowSharePage(SharePage.People, share.ShareId);
            actions.Children.Add(people);
        }

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(stack, 0);
        grid.Children.Add(stack);
        if (actions.Children.Count > 0)
        {
            Grid.SetColumn(actions, 1);
            grid.Children.Add(actions);
        }

        var row = ListRow(grid, ShareName(share));
        AutomationProperties.SetHelpText(row, share.Row.Summary);
        return row;
    }

    private Grid ShareMemberRow(ShareRow share, ShareMemberRow member)
    {
        var row = new Grid { Margin = new Thickness(0, 7, 0, 0) };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var text = PersonLabel(member.Person, member.Name, member.Detail);
        var tag = new ShareMemberActionTag(share.ShareId, member.ProfileId, member.Name, ShareName(share));
        Grid.SetColumn(text, 0);
        row.Children.Add(text);

        var actions = new StackPanel
        {
            Orientation = WpfOrientation.Horizontal,
            HorizontalAlignment = WpfHorizontalAlignment.Right,
        };
        if (member.CanChangeRole)
        {
            var roleBox = new WpfComboBox
            {
                MinWidth = 86,
                Tag = tag,
                Margin = new Thickness(8, 0, 0, 0),
            };
            foreach (var item in ShareRoles)
            {
                roleBox.Items.Add(item);
            }
            roleBox.SelectedItem = string.IsNullOrWhiteSpace(member.Role) ? "reader" : member.Role;
            roleBox.SelectionChanged += ShareMemberRole_Changed;
            actions.Children.Add(roleBox);
        }
        if (member.CanRevoke)
        {
            var revoke = new WpfButton
            {
                Content = "Remove",
                Tag = tag,
                Margin = new Thickness(8, 0, 0, 0),
            };
            revoke.Click += RevokeShareMember_Click;
            actions.Children.Add(revoke);
        }

        if (actions.Children.Count > 0)
        {
            Grid.SetColumn(actions, 1);
            row.Children.Add(actions);
        }

        return row;
    }

    private DockPanel PersonLabel(SharePerson? person, string name, string detail)
    {
        var row = new DockPanel { VerticalAlignment = VerticalAlignment.Center };
        if (person is { AvatarPng.Length: > 0 })
        {
            using var data = new System.IO.MemoryStream(Convert.FromBase64String(person.AvatarPng));
            var image = BitmapFrame.Create(data, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
            row.Children.Add(new System.Windows.Controls.Image {
                Source = image, Width = 28, Height = 28, Margin = new Thickness(0, 0, 9, 0)
            });
        }
        var labels = new StackPanel();
        var title = new DockPanel { HorizontalAlignment = WpfHorizontalAlignment.Left };
        if (person is { Badge.Length: > 0 })
        {
            var badge = new Border {
                Width = 14, Height = 14, CornerRadius = new CornerRadius(7),
                Margin = new Thickness(4, 0, 0, 0), ToolTip = person.Badge,
                Background = new SolidColorBrush(person.Indirect
                    ? System.Windows.Media.Color.FromRgb(142, 142, 147)
                    : System.Windows.Media.Color.FromRgb(10, 132, 255)),
                Child = new TextBlock { Text = "✓", FontSize = 10, FontWeight = FontWeights.Bold,
                    Foreground = System.Windows.Media.Brushes.White, TextAlignment = TextAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center }
            };
            AutomationProperties.SetName(badge, person.Badge);
            DockPanel.SetDock(badge, Dock.Right);
            title.Children.Add(badge);
        }
        title.Children.Add(new TextBlock { Text = name, TextTrimming = TextTrimming.CharacterEllipsis });
        labels.Children.Add(title);
        labels.Children.Add(ShareDetail(detail));
        row.Children.Add(labels);
        return row;
    }

    private DockPanel PendingShareInviteText(PendingShareInviteRow invite)
    {
        var display = string.IsNullOrWhiteSpace(invite.DisplayName)
            ? "Pending contact"
            : invite.DisplayName;
        var role = string.IsNullOrWhiteSpace(invite.RoleLabel) ? invite.Role : invite.RoleLabel;
        var status = string.IsNullOrWhiteSpace(invite.StatusLabel) ? invite.Status : invite.StatusLabel;
        return PersonLabel(invite.Person, display, $"{role} \u00b7 {status}");
    }

    private TextBlock ShareDetail(string text) =>
        new()
        {
            Text = text,
            Foreground = (WpfBrush)FindResource("IrisMutedBrush"),
            TextTrimming = TextTrimming.CharacterEllipsis,
            FontSize = 12,
        };

    private static string ShareName(ShareRow share) =>
        string.IsNullOrWhiteSpace(share.DisplayName) ? "Shared folder" : share.DisplayName.Trim();

    private WpfButton ShareActionButton(string text, string shareId) =>
        new()
        {
            Content = text,
            Tag = shareId,
            Margin = new Thickness(8, 0, 0, 0),
        };

    private bool OpenShareDialogFromLink(string input)
    {
        var classification = IrisDriveNativeCore.ClassifyLinkInput(input);
        if (!string.Equals(classification.Kind, "share_dialog", StringComparison.Ordinal))
        {
            return false;
        }

        OpenShareDialogFromLink(classification);
        return true;
    }

    private void OpenShareDialogFromLink(IrisDriveLinkInputClassification classification)
    {
        SelectPage("shares");
        Show();
        if (WindowState == System.Windows.WindowState.Minimized)
        {
            WindowState = System.Windows.WindowState.Normal;
        }
        Activate();
        ShowSharePage(SharePage.Create);

        if (!classification.IsValid || string.IsNullOrWhiteSpace(classification.ShareSourcePath))
        {
            ShowSharesNotice(string.IsNullOrWhiteSpace(classification.Error)
                ? "Share folder path is required."
                : classification.Error.Trim());
            return;
        }

        ShareSourceBox.Text = classification.ShareSourcePath.Trim();

        var recipient = classification.ShareRecipientDisplayName;
        ShowSharesNotice(string.IsNullOrWhiteSpace(recipient)
            ? "Share folder selected"
            : $"Share folder selected for {recipient}");
    }

    private bool OpenContentLinkFromLink(string input)
    {
        var classification = IrisDriveNativeCore.ClassifyLinkInput(input);
        if (!string.Equals(classification.Kind, "nhash_file", StringComparison.Ordinal)
            && !string.Equals(classification.Kind, "mutable_file", StringComparison.Ordinal))
        {
            return false;
        }

        Show();
        if (WindowState == System.Windows.WindowState.Minimized)
        {
            WindowState = System.Windows.WindowState.Normal;
        }
        Activate();

        var label = string.IsNullOrWhiteSpace(classification.OpenDisplayName)
            ? "file"
            : classification.OpenDisplayName.Trim();
        if (!classification.IsValid || string.IsNullOrWhiteSpace(classification.LocalOpenUrl))
        {
            NoticeText.Text = string.IsNullOrWhiteSpace(classification.Error)
                ? $"Could not open {label}"
                : classification.Error.Trim();
            return true;
        }

        var choice = ShowContentLinkDialog(label);
        if (choice == ContentLinkDialogChoice.Open)
        {
            NoticeText.Text = $"Opening {label}";
            service.OpenUri(classification.LocalOpenUrl.Trim());
        }
        else if (choice == ContentLinkDialogChoice.Save)
        {
            _ = ImportContentLinkAsync(classification.NormalizedInput, label);
        }
        return true;
    }

    private ContentLinkDialogChoice ShowContentLinkDialog(string label)
    {
        var choice = ContentLinkDialogChoice.Cancel;
        var title = new TextBlock
        {
            Text = $"Open {label}?",
            FontSize = 20,
            FontWeight = FontWeights.SemiBold,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 0, 0, 10),
        };
        var detail = new TextBlock
        {
            Text = "Open it now or save a copy to Iris Drive.",
            Foreground = (WpfBrush)FindResource("IrisMutedBrush"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 0, 0, 18),
        };
        var cancel = new WpfButton { Content = "Cancel", MinWidth = 92 };
        var save = new WpfButton
        {
            Content = "Save to Drive",
            MinWidth = 116,
            Margin = new Thickness(8, 0, 0, 0),
        };
        var open = new WpfButton
        {
            Content = "Open",
            Style = (Style)FindResource("PrimaryButton"),
            MinWidth = 92,
            Margin = new Thickness(8, 0, 0, 0),
        };
        var buttons = new StackPanel
        {
            Orientation = WpfOrientation.Horizontal,
            HorizontalAlignment = WpfHorizontalAlignment.Right,
        };
        buttons.Children.Add(cancel);
        buttons.Children.Add(save);
        buttons.Children.Add(open);

        var body = new StackPanel { Margin = new Thickness(18), Width = 400 };
        body.Children.Add(title);
        body.Children.Add(detail);
        body.Children.Add(buttons);

        var dialog = new Window
        {
            Title = "Open Iris Drive link",
            Owner = this,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ResizeMode = ResizeMode.NoResize,
            SizeToContent = SizeToContent.WidthAndHeight,
            Content = body,
        };

        cancel.Click += (_, _) => dialog.Close();
        save.Click += (_, _) =>
        {
            choice = ContentLinkDialogChoice.Save;
            dialog.Close();
        };
        open.Click += (_, _) =>
        {
            choice = ContentLinkDialogChoice.Open;
            dialog.Close();
        };
        dialog.ShowDialog();
        return choice;
    }

    private async Task ImportContentLinkAsync(string link, string label)
    {
        if (string.IsNullOrWhiteSpace(link))
        {
            NoticeText.Text = $"Could not save {label}";
            return;
        }

        try
        {
            NoticeText.Text = $"Saving {label}";
            await service.ImportContentLinkAsync(link);
            NoticeText.Text = $"Saved {label} to Iris Drive";
            await RefreshAsync();
        }
        catch (Exception error)
        {
            NoticeText.Text = error.Message;
        }
    }

    private async void CreateShare_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            await service.CreateShareAsync(ShareSourceBox.Text);
            ShareSourceBox.Text = "";
            ShowSharePage(SharePage.List);
            ShowSharesNotice("Share created");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    private async void AcceptShareInvite_Click(object sender, RoutedEventArgs e)
    {
        var link = ShareInviteBox.Text.Trim();
        if (link.Length == 0)
        {
            ShowSharesNotice("Paste a share link");
            return;
        }

        try
        {
            await service.AcceptShareInviteAsync(link);
            ShareInviteBox.Text = "";
            ShowSharePage(SharePage.List);
            ShowSharesNotice("Opening shared item");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    private async void AddShareShortcut_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not WpfButton { Tag: string shareId })
        {
            return;
        }

        try
        {
            await service.AddShareShortcutAsync(shareId);
            ShowSharesNotice("Added to My Drive");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    private void OpenShare_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not WpfButton { Tag: string path })
        {
            return;
        }

        try
        {
            service.OpenDrivePath(path);
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    private async void RepairShare_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not WpfButton { Tag: string shareId })
        {
            return;
        }

        try
        {
            await service.RepairShareWrapsAsync(shareId);
            ShowSharesNotice("Share access repaired");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    /// Manage the independent guest links for this shared item.
    private void ShowInviteShareMember_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not WpfButton { Tag: ShareRow share })
        {
            return;
        }

        var shareName = ShareName(share);
        var ext = System.IO.Path.GetExtension(share.Location).ToLowerInvariant();
        var view = new WpfRadioButton
        {
            Content = ext == ".irisform" ? "Respond" : "View",
            GroupName = "ShareLinkRole",
            IsChecked = true,
            Margin = new Thickness(0, 0, 18, 0),
        };
        var edit = new WpfRadioButton { Content = ext == ".irisform" ? "Edit form" : "Edit", GroupName = "ShareLinkRole" };
        var roles = new StackPanel
        {
            Orientation = WpfOrientation.Horizontal,
            Margin = new Thickness(0, 6, 0, 14),
        };
        roles.Children.Add(view);
        var comment = new WpfRadioButton { Content = "Comment", GroupName = "ShareLinkRole", Margin = new Thickness(0,0,18,0) };
        if (ext is ".irisdoc" or ".irissheet" or ".irisslides") roles.Children.Add(comment);
        if (ext == ".irisform") {
            roles.Children.Add(new Expander { Header = "Form collaborators", Content = edit });
        } else {
            roles.Children.Add(edit);
        }
        string Permission() => edit.IsChecked == true ? "editor" : comment.IsChecked == true ? "commenter" : "reader";

        var notice = new TextBlock
        {
            Foreground = (WpfBrush)FindResource("IrisSuccessBrush"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 0, 0, 12),
            Visibility = Visibility.Collapsed,
        };
        var disable = new WpfButton { Content = "Remove link", MinWidth = 108 };
        var done = new WpfButton { Content = "Done", MinWidth = 80 };
        var copy = new WpfButton
        {
            Content = "Create or copy link",
            Style = (Style)FindResource("PrimaryButton"),
            MinWidth = 100,
            Margin = new Thickness(8, 0, 0, 0),
            IsDefault = true,
        };
        var buttons = new DockPanel { LastChildFill = false };
        DockPanel.SetDock(disable, Dock.Left);
        DockPanel.SetDock(copy, Dock.Right);
        DockPanel.SetDock(done, Dock.Right);
        buttons.Children.Add(disable);
        buttons.Children.Add(copy);
        buttons.Children.Add(done);

        var body = new StackPanel { Margin = new Thickness(18), Width = 420 };
        body.Children.Add(new TextBlock
        {
            Text = $"Share \u201c{shareName}\u201d",
            FontSize = 20,
            FontWeight = FontWeights.SemiBold,
            TextTrimming = TextTrimming.CharacterEllipsis,
            Margin = new Thickness(0, 0, 0, 12),
        });
        body.Children.Add(new TextBlock
        {
            Text = "People with the link can",
            Style = (Style)FindResource("FieldName"),
        });
        body.Children.Add(roles);
        body.Children.Add(new TextBlock
        {
            Text = "Each link works in a browser or Drive while your device is offline.",
            Foreground = (WpfBrush)FindResource("IrisMutedBrush"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 0, 0, 14),
        });
        body.Children.Add(notice);
        body.Children.Add(buttons);

        var dialog = new Window
        {
            Title = "Share",
            Owner = this,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            ResizeMode = ResizeMode.NoResize,
            SizeToContent = SizeToContent.WidthAndHeight,
            Content = body,
        };

        void ShowDialogNotice(string text, bool failed)
        {
            notice.Text = text;
            notice.Foreground = (WpfBrush)FindResource(failed ? "IrisMutedBrush" : "IrisSuccessBrush");
            notice.Visibility = Visibility.Visible;
        }

        done.Click += (_, _) => dialog.Close();
        copy.Click += async (_, _) =>
        {
            copy.IsEnabled = false;
            try
            {
                var status = await service.CreateShareJoinLinkAsync(
                    share.ShareId,
                    Permission());
                if (string.IsNullOrWhiteSpace(status.LastShareInviteUrl))
                {
                    ShowDialogNotice("Link unavailable", failed: true);
                }
                else
                {
                    WpfClipboard.SetText(status.LastShareInviteUrl);
                    ShowDialogNotice("Link copied", failed: false);
                    ShowSharesNotice("Link copied");
                }
            }
            catch (Exception error)
            {
                ShowDialogNotice(error.Message, failed: true);
            }
            finally
            {
                copy.IsEnabled = true;
            }
        };
        disable.Click += async (_, _) =>
        {
            disable.IsEnabled = false;
            try
            {
                var permission = Permission();
                IReadOnlyList<string>? keepContributors = null;
                if (permission == "editor" && share.LinkContributors.Count > 0)
                {
                    var names = string.Join(", ", share.LinkContributors.Select(c => c.Name));
                    var choice = System.Windows.MessageBox.Show(
                        $"{names} edited via this link.\n\nYes: Remove link and keep them as permanent editors.\nNo: Remove link only.\nCancel: Keep the link.",
                        "Remove edit link?",
                        MessageBoxButton.YesNoCancel,
                        MessageBoxImage.Question);
                    if (choice == MessageBoxResult.Cancel)
                    {
                        disable.IsEnabled = true;
                        return;
                    }
                    if (choice == MessageBoxResult.Yes)
                    {
                        keepContributors = share.LinkContributors.Select(c => c.ProfileId).ToArray();
                    }
                }
                await service.RemoveShareJoinLinkAsync(share.ShareId, permission, keepContributors);
                ShowSharesNotice(keepContributors is { Count: > 0 }
                    ? "Link removed; editors kept."
                    : "Link removed.");
                dialog.Close();
            }
            catch (Exception error)
            {
                ShowDialogNotice(error.Message, failed: true);
                disable.IsEnabled = true;
            }
        };
        dialog.ShowDialog();
    }

    private async void RevokeShareMember_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not WpfButton { Tag: ShareMemberActionTag tag })
        {
            return;
        }

        if (!ConfirmShareAction(
                "Remove access?",
                $"{tag.MemberName} will no longer get changes to \u201c{tag.ShareName}\u201d.",
                "Remove"))
        {
            return;
        }

        try
        {
            await service.RevokeShareMemberAsync(tag.ShareId, tag.ProfileId);
            ShowSharesNotice("Access removed");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }

    private async void ShareMemberRole_Changed(object sender, SelectionChangedEventArgs e)
    {
        if (sender is not WpfComboBox { Tag: ShareMemberActionTag tag, SelectedItem: string role })
        {
            return;
        }

        try
        {
            await service.SetShareMemberRoleAsync(tag.ShareId, tag.ProfileId, role);
            ShowSharesNotice("Share role updated");
            await RefreshAsync();
        }
        catch (Exception error)
        {
            ShowSharesNotice(error.Message);
        }
    }
}

public sealed record ShareMemberActionTag(
    string ShareId,
    string ProfileId,
    string MemberName,
    string ShareName);
