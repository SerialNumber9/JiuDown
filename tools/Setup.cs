using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Windows.Forms;

internal static class Setup
{
    private const string AppName = "JiuDown";

    [STAThread]
    private static int Main()
    {
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);

        try
        {
            using (var form = new SetupForm())
            {
                return form.ShowDialog() == DialogResult.OK ? 0 : 1;
            }
        }
        catch (Exception error)
        {
            MessageBox.Show("安装失败：" + error.Message, AppName,
                MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }

    private sealed class SetupForm : Form
    {
        private readonly TextBox pathBox = new TextBox();
        private readonly Button browseButton = new Button();
        private readonly CheckBox desktopShortcut = new CheckBox();
        private readonly CheckBox startMenuShortcut = new CheckBox();
        private readonly CheckBox launchAfter = new CheckBox();
        private readonly Label status = new Label();
        private readonly ProgressBar progress = new ProgressBar();
        private readonly Button installButton = new Button();
        private readonly Button cancelButton = new Button();
        private bool installing;

        internal SetupForm()
        {
            Text = AppName + " 安装向导";
            Width = 500;
            Height = 320;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            ShowIcon = false;
            Font = new Font("Microsoft YaHei UI", 9.5F);

            var heading = new Label
            {
                Text = "安装 JiuDown",
                Font = new Font("Microsoft YaHei UI", 15F, FontStyle.Bold),
                Left = 24,
                Top = 18,
                Width = 430,
                Height = 32
            };

            var dirLabel = new Label
            {
                Text = "安装位置：",
                Left = 24,
                Top = 62,
                Width = 430,
                Height = 20
            };

            pathBox.Text = DefaultInstallDir();
            pathBox.Left = 24;
            pathBox.Top = 86;
            pathBox.Width = 354;
            pathBox.Height = 26;

            browseButton.Text = "浏览…";
            browseButton.Left = 386;
            browseButton.Top = 84;
            browseButton.Width = 74;
            browseButton.Height = 28;
            browseButton.Click += (sender, args) => BrowseFolder();

            desktopShortcut.Text = "创建桌面快捷方式";
            desktopShortcut.Checked = true;
            desktopShortcut.Left = 24;
            desktopShortcut.Top = 124;
            desktopShortcut.Width = 200;

            startMenuShortcut.Text = "创建开始菜单快捷方式";
            startMenuShortcut.Checked = true;
            startMenuShortcut.Left = 240;
            startMenuShortcut.Top = 124;
            startMenuShortcut.Width = 220;

            launchAfter.Text = "安装完成后启动 JiuDown";
            launchAfter.Checked = true;
            launchAfter.Left = 24;
            launchAfter.Top = 152;
            launchAfter.Width = 240;

            status.Text = "请确认安装位置后点击「开始安装」。";
            status.Left = 24;
            status.Top = 186;
            status.Width = 436;
            status.Height = 20;

            progress.Left = 24;
            progress.Top = 210;
            progress.Width = 436;
            progress.Height = 18;
            progress.Style = ProgressBarStyle.Continuous;

            installButton.Text = "开始安装";
            installButton.Left = 278;
            installButton.Top = 240;
            installButton.Width = 88;
            installButton.Height = 30;
            installButton.Click += async (sender, args) => await StartInstallAsync();

            cancelButton.Text = "取消";
            cancelButton.Left = 372;
            cancelButton.Top = 240;
            cancelButton.Width = 88;
            cancelButton.Height = 30;
            cancelButton.Click += (sender, args) =>
            {
                if (!installing)
                {
                    DialogResult = DialogResult.Cancel;
                    Close();
                }
            };

            AcceptButton = installButton;
            CancelButton = cancelButton;

            Controls.Add(heading);
            Controls.Add(dirLabel);
            Controls.Add(pathBox);
            Controls.Add(browseButton);
            Controls.Add(desktopShortcut);
            Controls.Add(startMenuShortcut);
            Controls.Add(launchAfter);
            Controls.Add(status);
            Controls.Add(progress);
            Controls.Add(installButton);
            Controls.Add(cancelButton);
        }

        protected override void OnFormClosing(FormClosingEventArgs e)
        {
            if (installing)
            {
                e.Cancel = true;
                return;
            }
            base.OnFormClosing(e);
        }

        private static string DefaultInstallDir()
        {
            string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (string.IsNullOrEmpty(localAppData))
            {
                localAppData = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
            }
            return Path.Combine(localAppData, AppName);
        }

        private void BrowseFolder()
        {
            using (var dialog = new FolderBrowserDialog())
            {
                dialog.Description = "选择 JiuDown 安装目录";
                dialog.SelectedPath = Directory.Exists(pathBox.Text) ? pathBox.Text : DefaultInstallDir();
                if (dialog.ShowDialog(this) == DialogResult.OK && !string.IsNullOrWhiteSpace(dialog.SelectedPath))
                {
                    string selected = dialog.SelectedPath.Trim();
                    string leaf = Path.GetFileName(selected.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar));
                    pathBox.Text = string.Equals(leaf, AppName, StringComparison.OrdinalIgnoreCase)
                        ? selected
                        : Path.Combine(selected, AppName);
                }
            }
        }

        private async System.Threading.Tasks.Task StartInstallAsync()
        {
            if (installing)
            {
                return;
            }
            string root = pathBox.Text.Trim();
            if (string.IsNullOrEmpty(root))
            {
                MessageBox.Show("请选择有效的安装目录。", AppName, MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }

            bool makeDesktop = desktopShortcut.Checked;
            bool makeStartMenu = startMenuShortcut.Checked;
            bool runAfter = launchAfter.Checked;

            installing = true;
            pathBox.Enabled = false;
            browseButton.Enabled = false;
            desktopShortcut.Enabled = false;
            startMenuShortcut.Enabled = false;
            launchAfter.Enabled = false;
            installButton.Enabled = false;
            cancelButton.Enabled = false;

            try
            {
                string targetExe = await System.Threading.Tasks.Task.Run(() => Install(root, makeDesktop, makeStartMenu));
                installing = false;
                if (runAfter && File.Exists(targetExe))
                {
                    Process.Start(new ProcessStartInfo
                    {
                        FileName = targetExe,
                        WorkingDirectory = root,
                        UseShellExecute = true
                    });
                }
                DialogResult = DialogResult.OK;
                Close();
            }
            catch (Exception error)
            {
                installing = false;
                pathBox.Enabled = true;
                browseButton.Enabled = true;
                desktopShortcut.Enabled = true;
                startMenuShortcut.Enabled = true;
                launchAfter.Enabled = true;
                installButton.Enabled = true;
                cancelButton.Enabled = true;
                SetStatus("安装失败，请重试。", 0);
                MessageBox.Show("安装失败：" + error.Message, AppName,
                    MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        private void SetStatus(string text, int percent)
        {
            if (InvokeRequired)
            {
                BeginInvoke(new Action<string, int>(SetStatus), text, percent);
                return;
            }
            status.Text = text;
            progress.Value = Math.Max(0, Math.Min(100, percent));
            status.Refresh();
        }

        private string Install(string root, bool makeDesktop, bool makeStartMenu)
        {
            root = Path.GetFullPath(root);
            string bin = Path.Combine(root, "bin");
            string target = Path.Combine(root, AppName + ".exe");
            Directory.CreateDirectory(root);
            Directory.CreateDirectory(bin);
            try
            {
                string running = Application.ExecutablePath;
                if (Path.GetFullPath(running).StartsWith(root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                {
                    throw new InvalidOperationException("请先退出已安装的 JiuDown，再运行安装程序。");
                }
            }
            catch (InvalidOperationException)
            {
                throw;
            }
            catch { }

            SetStatus("释放程序文件…", 8);
            var assembly = Assembly.GetExecutingAssembly();
            using (var package = new ZipArchive(assembly.GetManifestResourceStream("payload.zip"), ZipArchiveMode.Read))
            {
                int count = 0;
                foreach (var entry in package.Entries)
                {
                    if (string.IsNullOrEmpty(entry.Name))
                    {
                        continue;
                    }
                    string normalized = entry.FullName.Replace('\\', '/');
                    string destination;
                    if (normalized.StartsWith("bin/", StringComparison.OrdinalIgnoreCase))
                    {
                        destination = Path.Combine(bin, entry.Name);
                    }
                    else if (normalized.Equals("app.ico", StringComparison.OrdinalIgnoreCase))
                    {
                        destination = Path.Combine(root, entry.Name);
                    }
                    else if (normalized.Equals("JiuDown.exe", StringComparison.OrdinalIgnoreCase))
                    {
                        destination = target;
                    }
                    else
                    {
                        continue;
                    }
                    using (var input = entry.Open())
                    using (var output = File.Create(destination))
                    {
                        input.CopyTo(output);
                    }
                    count++;
                    SetStatus("释放程序文件… " + count, Math.Min(75, 8 + count * 6));
                }
            }

            SetStatus("创建快捷方式…", 80);
            if (makeDesktop)
            {
                CreateShortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), AppName + ".lnk"), target, root, Path.Combine(root, "app.ico"));
            }
            if (makeStartMenu)
            {
                string programs = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.StartMenu), "Programs");
                Directory.CreateDirectory(programs);
                CreateShortcut(Path.Combine(programs, AppName + ".lnk"), target, root, Path.Combine(root, "app.ico"));
            }
            CreateUninstaller(Path.Combine(root, "uninstall.cmd"));
            SetStatus("安装完成", 100);
            System.Threading.Thread.Sleep(300);
            return target;
        }

        private static void CreateShortcut(string link, string target, string work, string icon)
        {
            var shell = Type.GetTypeFromProgID("WScript.Shell");
            var shortcut = shell.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null,
                Activator.CreateInstance(shell), new object[] { link });
            shortcut.GetType().InvokeMember("TargetPath", BindingFlags.SetProperty, null, shortcut, new object[] { target });
            shortcut.GetType().InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, shortcut, new object[] { work });
            shortcut.GetType().InvokeMember("IconLocation", BindingFlags.SetProperty, null, shortcut, new object[] { icon + ",0" });
            shortcut.GetType().InvokeMember("Description", BindingFlags.SetProperty, null, shortcut, new object[] { "JiuDown Desktop Downloader" });
            shortcut.GetType().InvokeMember("Save", BindingFlags.InvokeMethod, null, shortcut, null);
        }

        private static void CreateUninstaller(string path)
        {
            string root = Path.GetDirectoryName(path);
            string text = "@echo off\r\n" +
                "taskkill /f /im JiuDown.exe >nul 2>&1\r\n" +
                "del /q \"" + Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), AppName + ".lnk") + "\" >nul 2>&1\r\n" +
                "del /q \"" + Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.StartMenu), "Programs", AppName + ".lnk") + "\" >nul 2>&1\r\n" +
                "ping -n 2 127.0.0.1 >nul\r\n" +
                "rd /s /q \"" + root + "\"\r\n";
            File.WriteAllText(path, text);
        }
    }
}
