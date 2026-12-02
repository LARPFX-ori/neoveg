// Capítulos do YouTube
// --------------------
// Extensão que vem com o Neoveg. Monta a lista de capítulos para a descrição
// de um vídeo do YouTube a partir dos marcadores do projeto:
//
//   0:00 Início
//   1:25 Primeiro marcador
//
// O YouTube pede o primeiro capítulo em 0:00; sem marcador no início, a lista
// começa com "0:00 Início". Copia para a área de transferência (Windows) e
// grava um .txt ao lado do projeto.
//
// Licença: MIT OR Apache-2.0. Obra original dos contribuidores do Neoveg.

using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using ScriptPortal.Vegas;

public class CapitulosDoYoutube : ICustomCommandModule
{
    private Vegas vegas;

    public void InitializeModule(Vegas v)
    {
        vegas = v;
    }

    public System.Collections.ICollection GetCustomCommands()
    {
        var cmd = new CustomCommand(CommandCategory.Tools, "CapitulosDoYoutube");
        cmd.DisplayName = "Capítulos do YouTube";
        cmd.Invoked += (s, e) => Run();
        return new CustomCommand[] { cmd };
    }

    private void Run()
    {
        string text = Build(vegas.Project);
        string path = OutputPath(vegas.Project.FilePath);
        File.WriteAllText(path, text, new UTF8Encoding(false));
        bool copied = TryCopy(text);
        vegas.ShowMessage((copied ? "Capítulos copiados e salvos em " : "Capítulos salvos em ") + path);
    }

    // Lista de capítulos: um por marcador, em ordem de tempo, sem repetir o mesmo segundo.
    internal static string Build(Project project)
    {
        var marks = new List<KeyValuePair<long, string>>();
        foreach (Marker m in project.Markers)
        {
            long sec = (long)Math.Floor(m.Position.ToMilliseconds() / 1000.0);
            marks.Add(new KeyValuePair<long, string>(Math.Max(0, sec), m.Label ?? ""));
        }
        marks.Sort((a, b) => a.Key.CompareTo(b.Key));
        var sb = new StringBuilder();
        long last = -1;
        int n = 0;
        if (marks.Count == 0 || marks[0].Key > 0)
        {
            sb.Append("0:00 Início\n");
            last = 0;
        }
        foreach (var m in marks)
        {
            if (m.Key == last)
            {
                continue;
            }
            last = m.Key;
            n++;
            string label = m.Value.Trim().Length > 0 ? m.Value.Trim() : "Capítulo " + n;
            sb.Append(Clock(m.Key)).Append(' ').Append(label).Append('\n');
        }
        return sb.ToString();
    }

    internal static string Clock(long sec)
    {
        long h = sec / 3600, m = sec / 60 % 60, s = sec % 60;
        return h > 0 ? string.Format("{0}:{1:00}:{2:00}", h, m, s) : string.Format("{0}:{1:00}", m, s);
    }

    private static string OutputPath(string projectPath)
    {
        if (!string.IsNullOrEmpty(projectPath))
        {
            return Path.Combine(Path.GetDirectoryName(projectPath) ?? "",
                Path.GetFileNameWithoutExtension(projectPath) + " - capitulos.txt");
        }
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "capitulos.txt");
    }

    // A área de transferência só existe com o WinForms do Windows.
    private static bool TryCopy(string text)
    {
        try
        {
            var clip = Type.GetType("System.Windows.Forms.Clipboard, System.Windows.Forms");
            var set = clip?.GetMethod("SetText", new[] { typeof(string) });
            if (set == null)
            {
                return false;
            }
            set.Invoke(null, new object[] { text });
            return true;
        }
        catch
        {
            return false;
        }
    }
}
