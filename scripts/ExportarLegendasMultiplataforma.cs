// Script de fábrica do Neoveg — Exportar legendas multiplataforma.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta legendas de Project.CommandMarkers (ou Regiões como fallback) para
// YouTube (.sbv), DVD Architect (.sub), Windows Media SAMI (.smi), QuickTime
// Text (.txt) e RealPlayer RealText (.rt).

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
    private const long DefaultDurationMs = 4000;

    private sealed class Cue
    {
        public long StartMs;
        public long EndMs;
        public string Text;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        var cues = CollectCues(vegas.Project);
        if (cues.Count == 0)
        {
            MessageBox.Show(
                "Nenhuma legenda encontrada em Project.CommandMarkers nem em Project.Regions.",
                "Exportar legendas multiplataforma",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        int fmtIndex = 0;
        using (var form = new Form())
        {
            form.Text = "Exportar legendas multiplataforma — Neoveg";
            form.ClientSize = new Size(440, 175);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;

            var lbl = new Label { Text = string.Format("{0} legenda(s) pronta(s). Escolha o formato de saída:", cues.Count), Left = 14, Top = 16, Width = 410 };
            var cmb = new ComboBox { Left = 14, Top = 46, Width = 410, DropDownStyle = ComboBoxStyle.DropDownList };
            cmb.Items.AddRange(new object[]
            {
                "YouTube SubViewer (.sbv)",
                "DVD Architect (.sub)",
                "Windows Media Player SAMI (.smi)",
                "QuickTime Text / QTtext (.txt)",
                "RealPlayer RealText (.rt)"
            });
            cmb.SelectedIndex = 0;

            var ok = new Button { Text = "Salvar como...", DialogResult = DialogResult.OK, Left = 224, Top = 122, Width = 108, Height = 32 };
            var cancel = new Button { Text = "Cancelar", DialogResult = DialogResult.Cancel, Left = 338, Top = 122, Width = 86, Height = 32 };
            form.Controls.AddRange(new Control[] { lbl, cmb, ok, cancel });
            form.AcceptButton = ok;
            form.CancelButton = cancel;
            if (form.ShowDialog() != DialogResult.OK) return;
            fmtIndex = cmb.SelectedIndex;
        }

        string ext, filter;
        switch (fmtIndex)
        {
            case 1: ext = "sub"; filter = "DVD Architect (*.sub)|*.sub"; break;
            case 2: ext = "smi"; filter = "SAMI Windows Media (*.smi)|*.smi"; break;
            case 3: ext = "txt"; filter = "QuickTime Text (*.txt)|*.txt"; break;
            case 4: ext = "rt"; filter = "RealText (*.rt)|*.rt"; break;
            default: ext = "sbv"; filter = "YouTube SBV (*.sbv)|*.sbv"; break;
        }

        string outPath;
        using (var dlg = new SaveFileDialog())
        {
            dlg.Title = "Salvar legendas";
            dlg.Filter = filter;
            dlg.DefaultExt = ext;
            dlg.OverwritePrompt = true;
            if (!string.IsNullOrEmpty(vegas.Project.FilePath))
            {
                string dir = Path.GetDirectoryName(vegas.Project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir)) dlg.InitialDirectory = dir;
                dlg.FileName = Path.GetFileNameWithoutExtension(vegas.Project.FilePath) + "." + ext;
            }
            else
            {
                dlg.FileName = "legendas." + ext;
            }
            if (dlg.ShowDialog() != DialogResult.OK) return;
            outPath = dlg.FileName;
        }

        string payload;
        switch (fmtIndex)
        {
            case 1: payload = FormatDvdArchitectSub(cues); break;
            case 2: payload = FormatSami(cues); break;
            case 3: payload = FormatQuickTime(cues); break;
            case 4: payload = FormatRealText(cues); break;
            default: payload = FormatSbv(cues); break;
        }

        File.WriteAllText(outPath, payload, new UTF8Encoding(false));
        MessageBox.Show(
            string.Format("{0} legenda(s) exportada(s) para:\n{1}", cues.Count, outPath),
            "Exportar legendas multiplataforma",
            MessageBoxButtons.OK,
            MessageBoxIcon.Information);
    }

    private static List<Cue> CollectCues(Project p)
    {
        var raw = new List<KeyValuePair<long, string>>();
        foreach (CommandMarker cm in p.CommandMarkers)
        {
            if (cm == null) continue;
            string name = cm.CommandType != null ? (cm.CommandType.Name ?? "") : "";
            if (!name.StartsWith("CEA", StringComparison.OrdinalIgnoreCase) &&
                !name.Equals("Caption", StringComparison.OrdinalIgnoreCase) &&
                !name.Equals("WMClosedCaption", StringComparison.OrdinalIgnoreCase))
                continue;
            long ms = Math.Max(0L, (long)Math.Round(cm.Position.ToMilliseconds()));
            raw.Add(new KeyValuePair<long, string>(ms, (cm.CommandParameter ?? "").Replace("\r\n", "\n").Trim()));
        }
        raw.Sort((a, b) => a.Key.CompareTo(b.Key));

        var cues = new List<Cue>();
        for (int i = 0; i < raw.Count; i++)
        {
            if (string.IsNullOrEmpty(raw[i].Value)) continue;
            long start = raw[i].Key;
            long end = start + DefaultDurationMs;
            if (i + 1 < raw.Count && raw[i + 1].Key > start)
                end = raw[i + 1].Key;
            cues.Add(new Cue { StartMs = start, EndMs = end, Text = raw[i].Value });
        }

        if (cues.Count == 0)
        {
            foreach (Region reg in p.Regions)
            {
                string txt = (reg.Label ?? "").Trim();
                if (string.IsNullOrEmpty(txt) || reg.Length <= new Timecode()) continue;
                cues.Add(new Cue
                {
                    StartMs = Math.Max(0L, (long)Math.Round(reg.Position.ToMilliseconds())),
                    EndMs = Math.Max(1L, (long)Math.Round(reg.End.ToMilliseconds())),
                    Text = txt
                });
            }
            cues.Sort((a, b) => a.StartMs.CompareTo(b.StartMs));
        }
        return cues;
    }

    private static string FormatSbv(List<Cue> cues)
    {
        var sb = new StringBuilder();
        foreach (Cue c in cues)
        {
            sb.Append(TsDot(c.StartMs)).Append(',').AppendLine(TsDot(c.EndMs));
            sb.AppendLine(c.Text);
            sb.AppendLine();
        }
        return sb.ToString();
    }

    private static string FormatDvdArchitectSub(List<Cue> cues)
    {
        var sb = new StringBuilder();
        int idx = 1;
        foreach (Cue c in cues)
        {
            sb.AppendFormat(CultureInfo.InvariantCulture, "{0:0000} {1} {2} {3}\n",
                idx++, TsColonCentis(c.StartMs), TsColonCentis(c.EndMs), c.Text.Replace('\n', ' '));
        }
        return sb.ToString();
    }

    private static string FormatSami(List<Cue> cues)
    {
        var sb = new StringBuilder();
        sb.AppendLine("<SAMI>");
        sb.AppendLine("<HEAD><TITLE>Neoveg Captions</TITLE></HEAD>");
        sb.AppendLine("<BODY>");
        foreach (Cue c in cues)
        {
            sb.AppendFormat(CultureInfo.InvariantCulture, "<SYNC Start={0}><P>{1}</P></SYNC>\n", c.StartMs, EscapeHtml(c.Text).Replace("\n", "<BR>"));
            sb.AppendFormat(CultureInfo.InvariantCulture, "<SYNC Start={0}><P>&nbsp;</P></SYNC>\n", c.EndMs);
        }
        sb.AppendLine("</BODY>");
        sb.AppendLine("</SAMI>");
        return sb.ToString();
    }

    private static string FormatQuickTime(List<Cue> cues)
    {
        var sb = new StringBuilder();
        sb.AppendLine("{QTtext}{timescale:1000}{font:Sans}{size:16}{justify:center}");
        foreach (Cue c in cues)
        {
            sb.Append('[').Append(TsDot(c.StartMs)).AppendLine("]");
            sb.AppendLine(c.Text);
            sb.Append('[').Append(TsDot(c.EndMs)).AppendLine("]");
            sb.AppendLine();
        }
        return sb.ToString();
    }

    private static string FormatRealText(List<Cue> cues)
    {
        var sb = new StringBuilder();
        sb.AppendLine("<window type=\"generic\" bgcolor=\"black\">");
        foreach (Cue c in cues)
        {
            sb.AppendFormat(CultureInfo.InvariantCulture, "<time begin=\"{0}\" end=\"{1}\"/>{2}<br/>\n",
                TsDot(c.StartMs), TsDot(c.EndMs), EscapeHtml(c.Text).Replace("\n", "<br/>"));
        }
        sb.AppendLine("</window>");
        return sb.ToString();
    }

    private static string TsDot(long ms)
    {
        long h = ms / 3600000;
        long m = (ms % 3600000) / 60000;
        long s = (ms % 60000) / 1000;
        long r = ms % 1000;
        return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}.{3:000}", h, m, s, r);
    }

    private static string TsColonCentis(long ms)
    {
        long h = ms / 3600000;
        long m = (ms % 3600000) / 60000;
        long s = (ms % 60000) / 1000;
        long cs = (ms % 1000) / 10;
        return string.Format(CultureInfo.InvariantCulture, "{0:00}:{1:00}:{2:00}:{3:00}", h, m, s, cs);
    }

    private static string EscapeHtml(string s)
    {
        return (s ?? "").Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;");
    }
}
