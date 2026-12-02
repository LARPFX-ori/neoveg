// Lista de mídia para entrega
// ---------------------------
// Extensão que vem com o Neoveg. Grava um .csv com todos os arquivos usados na
// timeline: nome, caminho, duração da mídia, quantas vezes aparece, onde
// aparece pela primeira vez e se está offline. Serve para entregar ou arquivar
// um projeto sem esquecer arquivo. O .csv fica ao lado do projeto.
//
// Licença: MIT OR Apache-2.0. Obra original dos contribuidores do Neoveg.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using ScriptPortal.Vegas;

public class ListaDeMidiaParaEntrega : ICustomCommandModule
{
    private Vegas vegas;

    public void InitializeModule(Vegas v)
    {
        vegas = v;
    }

    public System.Collections.ICollection GetCustomCommands()
    {
        var cmd = new CustomCommand(CommandCategory.Tools, "ListaDeMidiaParaEntrega");
        cmd.DisplayName = "Lista de mídia para entrega";
        cmd.Invoked += (s, e) => Run();
        return new CustomCommand[] { cmd };
    }

    private sealed class Use
    {
        public Media Media;
        public int Count;
        public double FirstMs = double.MaxValue;
    }

    private void Run()
    {
        string csv = Build(vegas.Project, out int files, out int offline);
        string path = OutputPath(vegas.Project.FilePath);
        // BOM: o Excel abre o UTF-8 com acentos certos
        File.WriteAllText(path, csv, new UTF8Encoding(true));
        vegas.ShowMessage(files + " arquivo(s)" + (offline > 0 ? ", " + offline + " offline" : "") + ": " + path);
    }

    internal static string Build(Project project, out int files, out int offline)
    {
        var uses = new Dictionary<string, Use>(StringComparer.OrdinalIgnoreCase);
        foreach (Track t in project.Tracks)
        {
            foreach (TrackEvent ev in t.Events)
            {
                Media m = ev.ActiveTake?.Media;
                if (m == null || string.IsNullOrEmpty(m.FilePath))
                {
                    continue;
                }
                if (!uses.TryGetValue(m.FilePath, out var u))
                {
                    u = new Use { Media = m };
                    uses[m.FilePath] = u;
                }
                u.Count++;
                u.FirstMs = Math.Min(u.FirstMs, ev.Start.ToMilliseconds());
            }
        }
        var list = new List<Use>(uses.Values);
        list.Sort((a, b) => a.FirstMs.CompareTo(b.FirstMs));
        var sb = new StringBuilder("Arquivo;Caminho;Duração;Usos;Primeiro uso;Offline\r\n");
        offline = 0;
        foreach (var u in list)
        {
            bool off = u.Media.IsOffline();
            if (off)
            {
                offline++;
            }
            sb.Append(Cell(Path.GetFileName(u.Media.FilePath))).Append(';')
              .Append(Cell(u.Media.FilePath)).Append(';')
              .Append(Clock(u.Media.Length.ToMilliseconds())).Append(';')
              .Append(u.Count.ToString(CultureInfo.InvariantCulture)).Append(';')
              .Append(Clock(u.FirstMs)).Append(';')
              .Append(off ? "sim" : "não").Append("\r\n");
        }
        files = list.Count;
        return sb.ToString();
    }

    internal static string Clock(double ms)
    {
        long t = (long)Math.Max(0, Math.Floor(ms / 1000.0));
        return string.Format(CultureInfo.InvariantCulture, "{0}:{1:00}:{2:00}", t / 3600, t / 60 % 60, t % 60);
    }

    // CSV com ponto e vírgula (Excel em português); aspas quando precisa
    private static string Cell(string s)
    {
        s = s ?? "";
        return s.IndexOfAny(new[] { ';', '"', '\n', '\r' }) < 0 ? s : "\"" + s.Replace("\"", "\"\"") + "\"";
    }

    private static string OutputPath(string projectPath)
    {
        if (!string.IsNullOrEmpty(projectPath))
        {
            return Path.Combine(Path.GetDirectoryName(projectPath) ?? "",
                Path.GetFileNameWithoutExtension(projectPath) + " - midia.csv");
        }
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "midia.csv");
    }
}
