// Script de fábrica do Neoveg — Exportar regiões como legendas.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta todas as regiões com rótulo da timeline como SubRip (.srt),
// WebVTT (.vtt), YouTube (.sbv) ou DVD Architect (.sub).

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private sealed class SubItem
    {
        public long StartMs;
        public long EndMs;
        public string Text;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        var items = new List<SubItem>();
        foreach (Region r in vegas.Project.Regions)
        {
            if (r.Length <= new Timecode()) continue;
            string txt = (r.Label ?? "").Trim();
            if (string.IsNullOrEmpty(txt)) continue;
            items.Add(new SubItem
            {
                StartMs = Math.Max(0L, (long)Math.Round(r.Position.ToMilliseconds())),
                EndMs = Math.Max(1L, (long)Math.Round(r.End.ToMilliseconds())),
                Text = txt
            });
        }
        items.Sort((a, b) => a.StartMs.CompareTo(b.StartMs));

        if (items.Count == 0)
        {
            MessageBox.Show(
                "Nenhuma região com texto foi encontrada na timeline. Crie regiões com a tecla R e adicione rótulos.",
                "Exportar regiões como legendas",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        string outPath;
        using (var dlg = new SaveFileDialog())
        {
            dlg.Title = "Exportar regiões como legendas";
            dlg.Filter = "SubRip (*.srt)|*.srt|WebVTT (*.vtt)|*.vtt|YouTube (*.sbv)|*.sbv|DVD Architect (*.sub)|*.sub";
            dlg.DefaultExt = "srt";
            dlg.OverwritePrompt = true;
            if (!string.IsNullOrEmpty(vegas.Project.FilePath))
            {
                string dir = Path.GetDirectoryName(vegas.Project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir)) dlg.InitialDirectory = dir;
                dlg.FileName = Path.GetFileNameWithoutExtension(vegas.Project.FilePath) + ".srt";
            }
            else
            {
                dlg.FileName = "regioes_legendas.srt";
            }
            if (dlg.ShowDialog() != DialogResult.OK) return;
            outPath = dlg.FileName;
        }

        string ext = (Path.GetExtension(outPath) ?? ".srt").ToLowerInvariant();
        string output;
        if (ext == ".vtt") output = BuildVtt(items);
        else if (ext == ".sbv") output = BuildSbv(items);
        else if (ext == ".sub") output = BuildDvdSub(items);
        else output = BuildSrt(items);

        File.WriteAllText(outPath, output, new UTF8Encoding(false));
        MessageBox.Show(
            string.Format("{0} região(ões) exportada(s) como legenda em:\n{1}", items.Count, outPath),
            "Exportar regiões como legendas",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static string BuildSrt(List<SubItem> items)
    {
        var sb = new StringBuilder();
        for (int i = 0; i < items.Count; i++)
        {
            sb.AppendLine((i + 1).ToString(CultureInfo.InvariantCulture));
            sb.Append(Ts(items[i].StartMs, ',')).Append(" --> ").AppendLine(Ts(items[i].EndMs, ','));
            sb.AppendLine(items[i].Text);
            sb.AppendLine();
        }
        return sb.ToString();
    }

    private static string BuildVtt(List<SubItem> items)
    {
        var sb = new StringBuilder();
        sb.AppendLine("WEBVTT");
        sb.AppendLine();
        foreach (var it in items)
        {
            sb.Append(Ts(it.StartMs, '.')).Append(" --> ").AppendLine(Ts(it.EndMs, '.'));
            sb.AppendLine(it.Text);
            sb.AppendLine();
        }
        return sb.ToString();
    }

    private static string BuildSbv(List<SubItem> items)
    {
        var sb = new StringBuilder();
        foreach (var it in items)
        {
            sb.Append(Ts(it.StartMs, '.')).Append(',').AppendLine(Ts(it.EndMs, '.'));
            sb.AppendLine(it.Text);
            sb.AppendLine();
        }
        return sb.ToString();
    }

    private static string BuildDvdSub(List<SubItem> items)
    {
        var sb = new StringBuilder();
        for (int i = 0; i < items.Count; i++)
        {
            sb.AppendFormat(CultureInfo.InvariantCulture, "{0:0000} {1} {2} {3}\n",
                i + 1, TsCentis(items[i].StartMs), TsCentis(items[i].EndMs), items[i].Text.Replace('\n', ' '));
        }
        return sb.ToString();
    }

    private static string Ts(long ms, char sep)
    {
        long h = ms / 3600000L;
        long m = (ms % 3600000L) / 60000L;
        long s = (ms % 60000L) / 1000L;
        long r = ms % 1000L;
        return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}{3}{4:000}", h, m, s, sep, r);
    }

    private static string TsCentis(long ms)
    {
        long h = ms / 3600000L;
        long m = (ms % 3600000L) / 60000L;
        long s = (ms % 60000L) / 1000L;
        long cs = (ms % 1000L) / 10L;
        return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}:{3:00}", h, m, s, cs);
    }
}
