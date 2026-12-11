// Script de fábrica do Neoveg — Exportar capítulos.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta marcadores (ou regiões) da timeline para YouTube, DVD Architect,
// FFMETADATA1 (FFmpeg), CSV ou texto simples.

using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private sealed class Chapter
    {
        public long StartMs;
        public long EndMs;
        public string Title;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        bool useRegions = false;
        int fmtIndex = 0;

        using (var form = new Form())
        {
            form.Text = "Exportar capítulos — Neoveg";
            form.ClientSize = new Size(430, 210);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;

            var lSrc = new Label { Text = "Origem dos capítulos:", Left = 14, Top = 16, Width = 155 };
            var cmbSrc = new ComboBox { Left = 176, Top = 13, Width = 238, DropDownStyle = ComboBoxStyle.DropDownList };
            cmbSrc.Items.AddRange(new object[]
            {
                string.Format("Marcadores ({0})", vegas.Project.Markers.Count),
                string.Format("Regiões ({0})", vegas.Project.Regions.Count)
            });
            cmbSrc.SelectedIndex = vegas.Project.Markers.Count > 0 ? 0 : 1;

            var lFmt = new Label { Text = "Formato de exportação:", Left = 14, Top = 56, Width = 155 };
            var cmbFmt = new ComboBox { Left = 176, Top = 53, Width = 238, DropDownStyle = ComboBoxStyle.DropDownList };
            cmbFmt.Items.AddRange(new object[]
            {
                "YouTube (00:00 Título)",
                "DVD Architect (.txt com timecode)",
                "FFmpeg Metadata (FFMETADATA1)",
                "Planilha CSV (.csv)"
            });
            cmbFmt.SelectedIndex = 0;

            var lblHint = new Label { Text = "Capítulos sem rótulo recebem numeração automática (Capítulo 1, 2...).", Left = 14, Top = 96, Width = 400, Height = 36 };
            var ok = new Button { Text = "Salvar como...", DialogResult = DialogResult.OK, Left = 216, Top = 156, Width = 106, Height = 32 };
            var cancel = new Button { Text = "Cancelar", DialogResult = DialogResult.Cancel, Left = 328, Top = 156, Width = 86, Height = 32 };

            form.Controls.AddRange(new Control[] { lSrc, cmbSrc, lFmt, cmbFmt, lblHint, ok, cancel });
            form.AcceptButton = ok;
            form.CancelButton = cancel;
            if (form.ShowDialog() != DialogResult.OK) return;

            useRegions = cmbSrc.SelectedIndex == 1;
            fmtIndex = cmbFmt.SelectedIndex;
        }

        var chapters = CollectChapters(vegas.Project, useRegions);
        if (chapters.Count == 0)
        {
            MessageBox.Show("Nenhum marcador ou região encontrado na timeline.", "Exportar capítulos", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return;
        }

        string ext = fmtIndex == 3 ? "csv" : "txt";
        string filter = fmtIndex == 3 ? "CSV (*.csv)|*.csv" : "Texto (*.txt)|*.txt|Todos (*.*)|*.*";
        string outPath;
        using (var dlg = new SaveFileDialog())
        {
            dlg.Title = "Salvar capítulos";
            dlg.Filter = filter;
            dlg.DefaultExt = ext;
            dlg.OverwritePrompt = true;
            if (!string.IsNullOrEmpty(vegas.Project.FilePath))
            {
                string dir = Path.GetDirectoryName(vegas.Project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir)) dlg.InitialDirectory = dir;
                dlg.FileName = Path.GetFileNameWithoutExtension(vegas.Project.FilePath) + "_capitulos." + ext;
            }
            else
            {
                dlg.FileName = "capitulos." + ext;
            }
            if (dlg.ShowDialog() != DialogResult.OK) return;
            outPath = dlg.FileName;
        }

        string content;
        switch (fmtIndex)
        {
            case 1: content = FormatDvd(chapters); break;
            case 2: content = FormatFfmetadata(chapters); break;
            case 3: content = FormatCsv(chapters); break;
            default: content = FormatYouTube(chapters); break;
        }

        File.WriteAllText(outPath, content, new UTF8Encoding(false));
        MessageBox.Show(
            string.Format("{0} capítulo(s) exportado(s) para:\n{1}", chapters.Count, outPath),
            "Exportar capítulos",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static List<Chapter> CollectChapters(Project p, bool useRegions)
    {
        var list = new List<Chapter>();
        long projEnd = Math.Max(0L, (long)Math.Round(p.Length.ToMilliseconds()));
        if (useRegions)
        {
            int idx = 1;
            foreach (Region r in p.Regions)
            {
                long s = Math.Max(0L, (long)Math.Round(r.Position.ToMilliseconds()));
                long e = Math.Max(s + 1, (long)Math.Round(r.End.ToMilliseconds()));
                string title = string.IsNullOrWhiteSpace(r.Label) ? ("Capítulo " + idx) : r.Label.Trim();
                list.Add(new Chapter { StartMs = s, EndMs = e, Title = title });
                idx++;
            }
            list.Sort((a, b) => a.StartMs.CompareTo(b.StartMs));
        }
        else
        {
            var raw = new List<Marker>();
            foreach (Marker m in p.Markers) raw.Add(m);
            raw.Sort((a, b) => a.Position.CompareTo(b.Position));
            for (int i = 0; i < raw.Count; i++)
            {
                long s = Math.Max(0L, (long)Math.Round(raw[i].Position.ToMilliseconds()));
                long e = (i + 1 < raw.Count)
                    ? Math.Max(s + 1, (long)Math.Round(raw[i + 1].Position.ToMilliseconds()))
                    : Math.Max(s + 1000, projEnd);
                string title = string.IsNullOrWhiteSpace(raw[i].Label) ? ("Capítulo " + (i + 1)) : raw[i].Label.Trim();
                list.Add(new Chapter { StartMs = s, EndMs = e, Title = title });
            }
        }
        return list;
    }

    private static string FormatYouTube(List<Chapter> list)
    {
        bool needsHours = list.Count > 0 && list[list.Count - 1].StartMs >= 3600000L;
        var sb = new StringBuilder();
        foreach (var ch in list)
        {
            long totalSec = ch.StartMs / 1000L;
            long h = totalSec / 3600L;
            long m = (totalSec % 3600L) / 60L;
            long s = totalSec % 60L;
            string ts = needsHours
                ? string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}", h, m, s)
                : string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}", m, s);
            sb.Append(ts).Append(' ').AppendLine(ch.Title);
        }
        return sb.ToString();
    }

    private static string FormatDvd(List<Chapter> list)
    {
        var sb = new StringBuilder();
        foreach (var ch in list)
            sb.Append(TsDot(ch.StartMs)).Append('\t').AppendLine(ch.Title);
        return sb.ToString();
    }

    private static string FormatFfmetadata(List<Chapter> list)
    {
        var sb = new StringBuilder();
        sb.AppendLine(";FFMETADATA1");
        foreach (var ch in list)
        {
            sb.AppendLine("[CHAPTER]");
            sb.AppendLine("TIMEBASE=1/1000");
            sb.AppendLine("START=" + ch.StartMs.ToString(CultureInfo.InvariantCulture));
            sb.AppendLine("END=" + ch.EndMs.ToString(CultureInfo.InvariantCulture));
            sb.AppendLine("title=" + ch.Title.Replace("=", "\\=").Replace(";", "\\;").Replace("#", "\\#"));
        }
        return sb.ToString();
    }

    private static string FormatCsv(List<Chapter> list)
    {
        var sb = new StringBuilder();
        sb.AppendLine("Indice,Inicio,Fim,Titulo");
        for (int i = 0; i < list.Count; i++)
        {
            string safe = "\"" + list[i].Title.Replace("\"", "\"\"") + "\"";
            sb.AppendFormat(CultureInfo.InvariantCulture, "{0},{1},{2},{3}\n",
                i + 1, TsDot(list[i].StartMs), TsDot(list[i].EndMs), safe);
        }
        return sb.ToString();
    }

    private static string TsDot(long ms)
    {
        long h = ms / 3600000L;
        long m = (ms % 3600000L) / 60000L;
        long s = (ms % 60000L) / 1000L;
        long r = ms % 1000L;
        return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}.{3:000}", h, m, s, r);
    }
}
