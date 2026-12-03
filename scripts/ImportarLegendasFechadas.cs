// Script de fábrica do Neoveg — Importar legendas fechadas (SRT / WebVTT).
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Lê legendas no formato SubRip (.srt) ou WebVTT (.vtt) e insere marcadores de
// comando CEA608CC1 em Project.CommandMarkers, incluindo marcadores de limpeza
// ao final de cada legenda quando há pausa antes da próxima.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private const long MaxFileBytes = 4 * 1024 * 1024;
    private const int MaxCues = 1800;
    private static readonly Regex HtmlTagPattern = new Regex(@"</?[a-zA-Z][^>]*>", RegexOptions.Compiled);

    private sealed class Cue
    {
        public long StartMs;
        public long EndMs;
        public string Text;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        string filePath;
        using (var dlg = new OpenFileDialog())
        {
            dlg.Title = "Importar legendas fechadas (SRT / WebVTT)";
            dlg.Filter = "Legendas (*.srt;*.vtt)|*.srt;*.vtt|SubRip (*.srt)|*.srt|WebVTT (*.vtt)|*.vtt|Todos os arquivos (*.*)|*.*";
            dlg.CheckFileExists = true;
            if (!string.IsNullOrEmpty(vegas.Project.FilePath))
            {
                string dir = Path.GetDirectoryName(vegas.Project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir))
                {
                    dlg.InitialDirectory = dir;
                }
            }
            if (dlg.ShowDialog() != DialogResult.OK || string.IsNullOrWhiteSpace(dlg.FileName))
            {
                return;
            }
            filePath = dlg.FileName;
        }

        if (!File.Exists(filePath))
        {
            vegas.ShowMessage("Importar legendas fechadas: arquivo não encontrado.");
            return;
        }
        var info = new FileInfo(filePath);
        if (info.Length > MaxFileBytes)
        {
            vegas.ShowMessage("Importar legendas fechadas: o arquivo excede o limite de 4 MiB.");
            return;
        }

        string raw = File.ReadAllText(filePath, Encoding.UTF8);
        if (raw.Length > 0 && raw[0] == '\uFEFF')
        {
            raw = raw.Substring(1);
        }

        List<Cue> cues = ParseSubtitles(raw);
        if (cues.Count == 0)
        {
            vegas.ShowMessage("Importar legendas fechadas: nenhuma legenda válida encontrada no arquivo.");
            return;
        }

        cues.Sort((a, b) =>
        {
            int cmp = a.StartMs.CompareTo(b.StartMs);
            return cmp != 0 ? cmp : a.EndMs.CompareTo(b.EndMs);
        });

        bool truncated = false;
        if (cues.Count > MaxCues)
        {
            cues.RemoveRange(MaxCues, cues.Count - MaxCues);
            truncated = true;
        }

        int added = 0;
        using (new UndoBlock("Importar legendas fechadas"))
        {
            for (int i = 0; i < cues.Count; i++)
            {
                Cue cue = cues[i];
                string comment = ShortLabel(cue.Text);
                vegas.Project.CommandMarkers.Add(new CommandMarker(
                    Timecode.FromMilliseconds(cue.StartMs),
                    MarkerCommandType.CEA608CC1,
                    cue.Text,
                    comment));
                added++;

                bool needsClear = cue.EndMs > cue.StartMs
                    && (i + 1 >= cues.Count || cues[i + 1].StartMs > cue.EndMs);
                if (needsClear)
                {
                    vegas.Project.CommandMarkers.Add(new CommandMarker(
                        Timecode.FromMilliseconds(cue.EndMs),
                        MarkerCommandType.CEA608CC1,
                        "",
                        ""));
                }
            }
        }

        string note = truncated ? string.Format(" (limitado a {0} legendas)", MaxCues) : "";
        vegas.ShowMessage(string.Format(
            "Importar legendas fechadas: {0} legenda(s) importada(s) de {1}{2}.",
            added,
            Path.GetFileName(filePath),
            note));
    }

    private static List<Cue> ParseSubtitles(string content)
    {
        var cues = new List<Cue>();
        string normalized = content.Replace("\r\n", "\n").Replace("\r", "\n");
        string[] lines = normalized.Split('\n');
        int i = 0;
        while (i < lines.Length)
        {
            string line = lines[i].Trim();
            if (string.IsNullOrEmpty(line))
            {
                i++;
                continue;
            }
            if (line.StartsWith("WEBVTT", StringComparison.OrdinalIgnoreCase)
                || line.StartsWith("NOTE", StringComparison.OrdinalIgnoreCase)
                || line.StartsWith("STYLE", StringComparison.OrdinalIgnoreCase)
                || line.StartsWith("REGION", StringComparison.OrdinalIgnoreCase))
            {
                while (i < lines.Length && !string.IsNullOrWhiteSpace(lines[i]))
                {
                    i++;
                }
                continue;
            }

            long startMs, endMs;
            if (!TryParseTimingLine(line, out startMs, out endMs))
            {
                i++;
                continue;
            }
            i++;

            var textLines = new List<string>();
            while (i < lines.Length && !string.IsNullOrWhiteSpace(lines[i]))
            {
                string cleaned = HtmlTagPattern.Replace(lines[i], "").Trim();
                if (!string.IsNullOrEmpty(cleaned))
                {
                    textLines.Add(cleaned);
                }
                i++;
            }

            if (textLines.Count > 0)
            {
                cues.Add(new Cue
                {
                    StartMs = startMs,
                    EndMs = endMs > startMs ? endMs : startMs,
                    Text = string.Join("\n", textLines),
                });
            }
        }
        return cues;
    }

    private static bool TryParseTimingLine(string line, out long startMs, out long endMs)
    {
        startMs = 0;
        endMs = 0;
        int arrow = line.IndexOf("-->", StringComparison.Ordinal);
        if (arrow < 0)
        {
            return false;
        }
        string left = line.Substring(0, arrow).Trim();
        string rightFull = line.Substring(arrow + 3).Trim();
        int space = rightFull.IndexOfAny(new[] { ' ', '\t' });
        string right = space >= 0 ? rightFull.Substring(0, space) : rightFull;

        return TryParseTimestampMs(left, out startMs) && TryParseTimestampMs(right, out endMs);
    }

    private static bool TryParseTimestampMs(string token, out long totalMs)
    {
        totalMs = 0;
        if (string.IsNullOrWhiteSpace(token))
        {
            return false;
        }
        string[] parts = token.Split(':');
        if (parts.Length < 2 || parts.Length > 3)
        {
            return false;
        }

        long hours = 0;
        long minutes;
        string secPart;
        if (parts.Length == 3)
        {
            if (!long.TryParse(parts[0], NumberStyles.None, CultureInfo.InvariantCulture, out hours)
                || !long.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out minutes))
            {
                return false;
            }
            secPart = parts[2];
        }
        else
        {
            if (!long.TryParse(parts[0], NumberStyles.None, CultureInfo.InvariantCulture, out minutes))
            {
                return false;
            }
            secPart = parts[1];
        }

        if (hours < 0 || hours > 48 || minutes < 0 || minutes >= 60)
        {
            return false;
        }

        int sep = secPart.IndexOfAny(new[] { ',', '.' });
        string wholeSec = sep >= 0 ? secPart.Substring(0, sep) : secPart;
        string frac = sep >= 0 ? secPart.Substring(sep + 1) : "0";
        long seconds;
        if (!long.TryParse(wholeSec, NumberStyles.None, CultureInfo.InvariantCulture, out seconds)
            || seconds < 0 || seconds >= 60)
        {
            return false;
        }

        if (frac.Length > 3)
        {
            frac = frac.Substring(0, 3);
        }
        else if (frac.Length < 3)
        {
            frac = frac.PadRight(3, '0');
        }
        long millis;
        if (!long.TryParse(frac, NumberStyles.None, CultureInfo.InvariantCulture, out millis)
            || millis < 0 || millis >= 1000)
        {
            return false;
        }

        totalMs = ((hours * 60L + minutes) * 60L + seconds) * 1000L + millis;
        return true;
    }

    private static string ShortLabel(string text)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return "";
        }
        string oneLine = text.Replace('\n', ' ').Trim();
        return oneLine.Length <= 64 ? oneLine : oneLine.Substring(0, 61) + "...";
    }
}
