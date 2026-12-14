using System;
using System.Diagnostics;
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
                return form.Run() ? 0 : 1;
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
        private readonly Label status = new Label();
        private readonly ProgressBar progress = new ProgressBar();
        private bool installed;

        internal SetupForm()
        {
            Text = AppName + " 安装";
            Width = 460;
            Height = 190;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            ShowIcon = false;

            var heading = new Label
            {
                Text = "安装 JiuDown",
                Font = new System.Drawing.Font("Microsoft YaHei UI", 15F, System.Drawing.FontStyle.Bold),
                Left = 24,
                Top = 20,
                Width = 390
            };
            status.Text = "准备安装…";
            status.Left = 24;
            status.Top = 60;
            status.Width = 390;
            progress.Left = 24;
            progress.Top = 96;
            progress.Width = 392;
            progress.Height = 22;
            progress.Style = ProgressBarStyle.Continuous;
            Controls.Add(heading);
            Controls.Add(status);
            Controls.Add(progress);
        }

        internal bool Run()
        {
            Shown += async (sender, args) =>
            {
                try
                {
                    await System.Threading.Tasks.Task.Run(new Action(Install));
                    installed = true;
                    DialogResult = DialogResult.OK;
                }
                catch (Exception error)
                {
                    MessageBox.Show("安装失败：" + error.Message, AppName,
                        MessageBoxButtons.OK, MessageBoxIcon.Error);
                    DialogResult = DialogResult.Cancel;
                }
                Close();
            };
            return ShowDialog() == DialogResult.OK && installed;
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

        private void Install()
        {
            string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (string.IsNullOrEmpty(localAppData))
            {
                localAppData = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "AppData", "Local");
            }
            string root = Path.Combine(localAppData, AppName);
            string bin = Path.Combine(root, "bin");
            string target = Path.Combine(root, AppName + ".exe");
            Directory.CreateDirectory(root);
            Directory.CreateDirectory(bin);
            try
            {
                string running = Application.ExecutablePath;
                if (Path.GetFullPath(running).StartsWith(Path.GetFullPath(root) + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                {
                    throw new InvalidOperationException("请先退出已安装的 JiuDown，再运行安装程序。");
                }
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
                    SetStatus("释放程序文件… " + count, 8 + count * 6);
                }
            }

            SetStatus("创建快捷方式…", 78);
            CreateShortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), AppName + ".lnk"), target, root, Path.Combine(root, "app.ico"));
            string programs = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.StartMenu), "Programs");
            Directory.CreateDirectory(programs);
            CreateShortcut(Path.Combine(programs, AppName + ".lnk"), target, root, Path.Combine(root, "app.ico"));
            CreateUninstaller(Path.Combine(root, "uninstall.cmd"));
            SetStatus("安装完成", 100);
            System.Threading.Thread.Sleep(350);
        }

        private static void CreateShortcut(string link, string target, string work, string icon)
        {
            var shell = Type.GetTypeFromProgID("WScript.Shell");
            var shortcut = shell.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null,
                Activator.CreateInstance(shell), new object[] { link });
            shortcut.GetType().InvokeMember("TargetPath", BindingFlags.SetProperty, null, shortcut, new object[] { target });
            shortcut.GetType().InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, shortcut, new object[] { work });
            shortcut.GetType().InvokeMember("IconLocation", BindingFlags.SetProperty, null, shortcut, new object[] { icon + ",0" });
            shortcut.GetType().InvokeMember("Description", BindingFlags.SetProperty, null, shortcut, new object[] { "JiuDown 桌面下载器" });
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
