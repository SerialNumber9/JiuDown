using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.IO.MemoryMappedFiles;
using System.Reflection;
using System.Windows.Forms;

internal static class PortableLauncher
{
    private const string AppName = "JiuDown";

    [STAThread]
    private static int Main()
    {
        try
        {
            string root = AppDomain.CurrentDomain.BaseDirectory;
            string data = Path.Combine(root, "data");
            string app = Path.Combine(data, "app");
            string executable = Path.Combine(app, AppName + ".exe");
            Directory.CreateDirectory(data);
            string portableMarker = Path.Combine(root, "portable.txt");
            if (!File.Exists(portableMarker))
            {
                File.WriteAllText(portableMarker, "JiuDown portable");
            }
            string launcher = Application.ExecutablePath;
            string launcherFile = Path.Combine(app, "launcher.txt");
            string versionFile = Path.Combine(data, "version.txt");
            using (File.Open(Path.Combine(data, "launcher.lock"), FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None))
            {
                using (var lengthReader = new StreamReader(Assembly.GetExecutingAssembly().GetManifestResourceStream("payload-length.txt")))
                using (var file = File.OpenRead(launcher))
                using (var mapping = MemoryMappedFile.CreateFromFile(file, null, 0, MemoryMappedFileAccess.Read, HandleInheritability.None, true))
                {
                    long length;
                    if (!long.TryParse(lengthReader.ReadToEnd().Trim(), out length) || length <= 0 || length >= file.Length)
                    {
                        throw new InvalidDataException("便携包载荷长度无效。");
                    }
                    using (var view = mapping.CreateViewStream(file.Length - length, length, MemoryMappedFileAccess.Read))
                    using (var archive = new ZipArchive(view, ZipArchiveMode.Read))
                    {
                        PrepareApp(archive, app, executable, versionFile);
                    }
                }
                string source = Path.GetFileName(launcher);
                if (!File.Exists(launcherFile) || File.ReadAllText(launcherFile) != source)
                {
                    WriteFile(launcherFile, delegate(Stream output)
                    {
                        using (var writer = new StreamWriter(output, new System.Text.UTF8Encoding(false), 1024, true))
                        {
                            writer.Write(source);
                        }
                    });
                }
                var start = new ProcessStartInfo(executable)
                {
                    WorkingDirectory = root,
                    UseShellExecute = false
                };
                using (var process = Process.Start(start))
                {
                    return process == null ? 1 : 0;
                }
            }
        }
        catch (Exception error)
        {
            MessageBox.Show("启动失败：" + error.Message, AppName,
                MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }

    private static void PrepareApp(ZipArchive archive, string app, string executable, string versionFile)
    {
        string version;
        using (var reader = new StreamReader(GetEntry(archive, "version.txt").Open()))
        {
            version = reader.ReadToEnd().Trim();
        }
        string current = File.Exists(versionFile) ? File.ReadAllText(versionFile).Trim() : "";
        string[] appFiles = { "JiuDown.exe", "app.ico", "runtime.json" };
        bool complete = true;
        foreach (string name in appFiles)
        {
            var expected = GetEntry(archive, name);
            var present = new FileInfo(Path.Combine(app, name));
            complete = complete && present.Exists && present.Length == expected.Length;
        }
        if (current == version && complete)
        {
            return;
        }
        if (File.Exists(executable) && AppIsRunning(executable))
        {
            throw new InvalidOperationException("请退出正在运行的便携版 JiuDown，再启动新版。");
        }
        Directory.CreateDirectory(app);
        foreach (string name in appFiles)
        {
            Extract(archive, name, Path.Combine(app, name));
        }
        Extract(archive, "version.txt", versionFile);
    }

    private static ZipArchiveEntry GetEntry(ZipArchive archive, string name)
    {
        var entry = archive.GetEntry(name);
        if (entry == null)
        {
            throw new InvalidDataException("便携包缺少 " + name + "。");
        }
        return entry;
    }

    private static void Extract(ZipArchive archive, string name, string destination)
    {
        using (var input = GetEntry(archive, name).Open())
        {
            WriteFile(destination, input.CopyTo);
        }
    }

    private static void WriteFile(string destination, Action<Stream> write)
    {
        string temp = destination + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var output = File.Open(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                write(output);
            }
            if (File.Exists(destination))
            {
                File.Replace(temp, destination, null);
            }
            else
            {
                File.Move(temp, destination);
            }
        }
        finally
        {
            File.Delete(temp);
        }
    }

    private static bool AppIsRunning(string executable)
    {
        foreach (var process in Process.GetProcessesByName(AppName))
        {
            using (process)
            {
                try
                {
                    if (String.Equals(process.MainModule.FileName, executable, StringComparison.OrdinalIgnoreCase))
                    {
                        return true;
                    }
                }
                catch (System.ComponentModel.Win32Exception)
                {
                    // An inaccessible process with the same name is unrelated.
                }
                catch (InvalidOperationException)
                {
                    // The process exited during the check.
                }
            }
        }
        return false;
    }
}
