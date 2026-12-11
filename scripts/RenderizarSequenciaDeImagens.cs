// Script de fábrica do Neoveg — Renderizar sequência de imagens.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta o projeto inteiro, a seleção de tempo ou cada região como sequência
// numerada de imagens usando os renderizadores de sequência do Neoveg.

using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private static readonly string[] ImageExts = new[]
    {
        "png", "jpg", "jpeg", "tif", "tiff", "tga", "bmp", "webp", "dpx", "exr", "qoi", "ppm", "cin"
    };

    private sealed class SeqOption
    {
        public RenderTemplate Template;
        public string Ext;
        public string Label;
        public override string ToString() => Label;
    }

    private sealed class RangeItem
    {
        public string Suffix;
        public Timecode Start;
        public Timecode Length;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null) return;

        Timecode projLen = vegas.Project.Length;
        if (projLen <= new Timecode())
        {
            MessageBox.Show("A linha do tempo está vazia; não há quadros para exportar.", "Renderizar sequência de imagens", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return;
        }

        var options = CollectImageTemplates(vegas);
        if (options.Count == 0)
        {
            MessageBox.Show("Nenhum renderizador de sequência de imagens disponível nesta sessão.", "Renderizar sequência de imagens", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }

        string defaultDir = DefaultOutputDir(vegas.Project);
        string defaultPrefix = DefaultPrefix(vegas.Project);
        bool hasSelection = vegas.Transport.SelectionLength > new Timecode();
        int regionCount = CountRegions(vegas.Project);

        string chosenDir;
        string chosenPrefix;
        int scope;
        SeqOption chosenOpt;

        using (var form = new Form())
        {
            form.Text = "Renderizar sequência de imagens — Neoveg";
            form.ClientSize = new Size(490, 320);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;
            form.MinimizeBox = false;

            var lDir = new Label { Text = "Pasta de saída:", Left = 14, Top = 14, Width = 140 };
            var txtDir = new TextBox { Text = defaultDir, Left = 14, Top = 36, Width = 368 };
            var btnBrowse = new Button { Text = "Procurar...", Left = 390, Top = 34, Width = 86, Height = 26 };
            btnBrowse.Click += (s, e) =>
            {
                using (var dlg = new FolderBrowserDialog())
                {
                    dlg.Description = "Escolha a pasta para a sequência de imagens";
                    if (Directory.Exists(txtDir.Text)) dlg.SelectedPath = txtDir.Text;
                    if (dlg.ShowDialog() == DialogResult.OK && !string.IsNullOrWhiteSpace(dlg.SelectedPath))
                        txtDir.Text = dlg.SelectedPath;
                }
            };

            var lPrefix = new Label { Text = "Prefixo dos quadros:", Left = 14, Top = 70, Width = 160 };
            var txtPrefix = new TextBox { Text = defaultPrefix, Left = 14, Top = 92, Width = 220 };

            var lFmt = new Label { Text = "Formato de imagem:", Left = 248, Top = 70, Width = 160 };
            var cmbFmt = new ComboBox { Left = 248, Top = 92, Width = 228, DropDownStyle = ComboBoxStyle.DropDownList };
            foreach (var opt in options) cmbFmt.Items.Add(opt);
            cmbFmt.SelectedIndex = 0;

            var grpScope = new GroupBox { Text = "Trecho a renderizar", Left = 14, Top = 132, Width = 462, Height = 104 };
            var rbProj = new RadioButton { Text = "Projeto inteiro", Left = 14, Top = 22, Width = 430, Checked = !hasSelection };
            var rbSel = new RadioButton { Text = "Seleção de loop (I/O)", Left = 14, Top = 48, Width = 430, Enabled = hasSelection, Checked = hasSelection };
            var rbReg = new RadioButton { Text = string.Format("Cada região em pasta/prefixo separado ({0})", regionCount), Left = 14, Top = 74, Width = 430, Enabled = regionCount > 0 };
            grpScope.Controls.AddRange(new Control[] { rbProj, rbSel, rbReg });

            var ok = new Button { Text = "Renderizar", DialogResult = DialogResult.OK, Left = 282, Top = 264, Width = 100, Height = 32 };
            var cancel = new Button { Text = "Cancelar", DialogResult = DialogResult.Cancel, Left = 390, Top = 264, Width = 86, Height = 32 };

            form.Controls.AddRange(new Control[] { lDir, txtDir, btnBrowse, lPrefix, txtPrefix, lFmt, cmbFmt, grpScope, ok, cancel });
            form.AcceptButton = ok;
            form.CancelButton = cancel;
            if (form.ShowDialog() != DialogResult.OK) return;

            chosenDir = (txtDir.Text ?? "").Trim();
            chosenPrefix = SanitizeName((txtPrefix.Text ?? "").Trim());
            if (string.IsNullOrEmpty(chosenPrefix)) chosenPrefix = "quadro";
            scope = rbReg.Checked ? 2 : (rbSel.Checked ? 1 : 0);
            chosenOpt = cmbFmt.SelectedIndex >= 0 && cmbFmt.SelectedIndex < options.Count ? options[cmbFmt.SelectedIndex] : options[0];
        }

        if (string.IsNullOrEmpty(chosenDir)) return;
        Directory.CreateDirectory(chosenDir);

        var ranges = new List<RangeItem>();
        if (scope == 1 && hasSelection)
        {
            ranges.Add(new RangeItem { Suffix = "", Start = vegas.Transport.SelectionStart, Length = vegas.Transport.SelectionLength });
        }
        else if (scope == 2)
        {
            int idx = 1;
            foreach (Region r in vegas.Project.Regions)
            {
                if (r.Length <= new Timecode()) continue;
                string lbl = SanitizeName(r.Label);
                string suf = string.IsNullOrEmpty(lbl) ? string.Format("_regiao_{0:00}", idx) : string.Format("_{0:00}_{1}", idx, lbl);
                ranges.Add(new RangeItem { Suffix = suf, Start = r.Position, Length = r.Length });
                idx++;
            }
        }
        else
        {
            ranges.Add(new RangeItem { Suffix = "", Start = new Timecode(), Length = projLen });
        }

        int done = 0;
        int errors = 0;
        var log = new StringBuilder();
        foreach (var item in ranges)
        {
            string outFile = Path.Combine(chosenDir, chosenPrefix + item.Suffix + "." + chosenOpt.Ext);
            var args = new RenderArgs
            {
                OutputFile = outFile,
                Start = item.Start,
                Length = item.Length,
                RenderTemplate = chosenOpt.Template
            };
            RenderStatus st = vegas.Render(args);
            if (st == RenderStatus.Complete)
            {
                done++;
                log.AppendLine("OK: " + outFile);
            }
            else if (st == RenderStatus.Canceled)
            {
                log.AppendLine("Cancelado pelo usuário.");
                break;
            }
            else
            {
                errors++;
                log.AppendLine("Erro: " + outFile);
            }
        }

        MessageBox.Show(
            string.Format("Sequência concluída: {0} trecho(s) exportado(s), {1} erro(s).\n\n{2}", done, errors, log.ToString()),
            "Renderizar sequência de imagens",
            MessageBoxButtons.OK,
            errors > 0 ? MessageBoxIcon.Warning : MessageBoxIcon.Information);
    }

    private static List<SeqOption> CollectImageTemplates(Vegas vegas)
    {
        var list = new List<SeqOption>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (string ext in ImageExts)
        {
            Renderer r = vegas.Renderers.FindByFileExtension(ext);
            if (r == null) continue;
            foreach (RenderTemplate t in r.Templates)
            {
                string key = ext + ":" + t.Name;
                if (!seen.Add(key)) continue;
                list.Add(new SeqOption
                {
                    Template = t,
                    Ext = r.FileExtension.TrimStart('.').ToLowerInvariant(),
                    Label = "[" + r.FileExtension.ToUpperInvariant() + "] " + t.Name
                });
            }
        }
        return list;
    }

    private static int CountRegions(Project p)
    {
        int n = 0;
        foreach (Region r in p.Regions)
            if (r.Length > new Timecode()) n++;
        return n;
    }

    private static string DefaultOutputDir(Project p)
    {
        if (!string.IsNullOrEmpty(p.FilePath))
        {
            string d = Path.GetDirectoryName(p.FilePath);
            if (!string.IsNullOrEmpty(d)) return Path.Combine(d, "sequencia_imagens");
        }
        string docs = Environment.GetFolderPath(Environment.SpecialFolder.MyVideos);
        return string.IsNullOrEmpty(docs) ? "." : Path.Combine(docs, "Neoveg_Sequencia");
    }

    private static string DefaultPrefix(Project p)
    {
        if (!string.IsNullOrEmpty(p.FilePath))
        {
            string stem = SanitizeName(Path.GetFileNameWithoutExtension(p.FilePath));
            if (!string.IsNullOrEmpty(stem)) return stem + "_";
        }
        return "quadro_";
    }

    private static string SanitizeName(string s)
    {
        if (string.IsNullOrWhiteSpace(s)) return "";
        var sb = new StringBuilder();
        foreach (char c in s.Trim())
        {
            if (char.IsLetterOrDigit(c) || c == '_' || c == '-') sb.Append(c);
            else if (c == ' ') sb.Append('_');
        }
        return sb.ToString();
    }
}
