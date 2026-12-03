// Script de fábrica do Neoveg — Renderizar em lote.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Renderiza o projeto inteiro, a seleção de tempo ou cada região em um ou mais
// formatos escolhidos numa única operação. Compatível com o Windows Forms real
// (Windows) e com a camada de formulários do Neoveg (Linux e macOS).

using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private sealed class TemplateItem
    {
        public readonly RenderTemplate Template;
        public readonly string Ext;
        public readonly string Display;

        public TemplateItem(RenderTemplate template)
        {
            Template = template;
            Ext = (template.Renderer != null ? template.Renderer.FileExtension : "") ?? "";
            string tag = Ext.Length > 0 ? "[" + Ext.ToUpperInvariant() + "] " : "";
            Display = tag + template.Name;
        }

        public override string ToString() => Display;
    }

    private sealed class RenderRange
    {
        public string Suffix;
        public Timecode Start;
        public Timecode Length;
    }

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        Timecode projectLen = vegas.Project.Length;
        if (projectLen <= new Timecode())
        {
            MessageBox.Show(
                "A linha do tempo está vazia; não há nada para renderizar.",
                "Renderizar em lote",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        var allTemplates = CollectTemplates(vegas);
        if (allTemplates.Count == 0)
        {
            MessageBox.Show(
                "Nenhum formato de renderização disponível.",
                "Renderizar em lote",
                MessageBoxButtons.OK,
                MessageBoxIcon.Warning);
            return;
        }

        string defaultDir = DefaultOutputDir(vegas.Project);
        string defaultPrefix = DefaultPrefix(vegas.Project, "lote");
        bool hasSelection = vegas.Transport.SelectionLength > new Timecode();
        int validRegions = CountValidRegions(vegas.Project);

        string chosenDir;
        string chosenPrefix;
        int scope; // 0 = projeto, 1 = seleção, 2 = regiões
        var chosenTemplates = new List<TemplateItem>();

        using (var form = new Form())
        {
            form.Text = "Renderizar em lote";
            form.ClientSize = new Size(520, 420);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;
            form.MinimizeBox = false;

            var lblDir = new Label { Text = "Pasta de saída:", Left = 14, Top = 14, Width = 120, Height = 20 };
            var txtDir = new TextBox { Text = defaultDir, Left = 14, Top = 36, Width = 398, Height = 24 };
            var btnBrowse = new Button { Text = "Procurar...", Left = 420, Top = 35, Width = 86, Height = 26 };
            btnBrowse.Click += (s, e) =>
            {
                using (var dlg = new FolderBrowserDialog())
                {
                    dlg.Description = "Escolha a pasta de saída";
                    if (Directory.Exists(txtDir.Text))
                    {
                        dlg.SelectedPath = txtDir.Text;
                    }
                    if (dlg.ShowDialog() == DialogResult.OK && !string.IsNullOrWhiteSpace(dlg.SelectedPath))
                    {
                        txtDir.Text = dlg.SelectedPath;
                    }
                }
            };

            var lblPrefix = new Label { Text = "Prefixo do arquivo:", Left = 14, Top = 68, Width = 140, Height = 20 };
            var txtPrefix = new TextBox { Text = defaultPrefix, Left = 14, Top = 90, Width = 492, Height = 24 };

            var grpScope = new GroupBox { Text = "Trecho", Left = 14, Top = 124, Width = 492, Height = 96 };
            var rbProject = new RadioButton { Text = "Projeto inteiro", Left = 14, Top = 22, Width = 460, Height = 22, Checked = true };
            var rbSelection = new RadioButton { Text = "Seleção de tempo", Left = 14, Top = 46, Width = 460, Height = 22, Enabled = hasSelection };
            var rbRegions = new RadioButton
            {
                Text = string.Format("Cada região ({0})", validRegions),
                Left = 14,
                Top = 70,
                Width = 460,
                Height = 22,
                Enabled = validRegions > 0,
            };
            grpScope.Controls.AddRange(new Control[] { rbProject, rbSelection, rbRegions });

            var grpFormats = new GroupBox { Text = "Formatos a renderizar", Left = 14, Top = 228, Width = 492, Height = 144 };
            var cmbTemplates = new ComboBox
            {
                Left = 12,
                Top = 22,
                Width = 310,
                Height = 24,
                DropDownStyle = ComboBoxStyle.DropDownList,
            };
            foreach (var item in allTemplates)
            {
                cmbTemplates.Items.Add(item);
            }
            cmbTemplates.SelectedIndex = DefaultTemplateIndex(allTemplates);

            var btnAdd = new Button { Text = "Adicionar", Left = 328, Top = 21, Width = 74, Height = 26 };
            var btnRemove = new Button { Text = "Remover", Left = 406, Top = 21, Width = 74, Height = 26 };
            var lstSelected = new ListBox { Left = 12, Top = 54, Width = 468, Height = 78 };

            if (cmbTemplates.SelectedIndex >= 0 && cmbTemplates.SelectedIndex < allTemplates.Count)
            {
                lstSelected.Items.Add(allTemplates[cmbTemplates.SelectedIndex]);
                lstSelected.SelectedIndex = 0;
            }

            btnAdd.Click += (s, e) =>
            {
                if (cmbTemplates.SelectedIndex < 0 || cmbTemplates.SelectedIndex >= allTemplates.Count)
                {
                    return;
                }
                TemplateItem picked = allTemplates[cmbTemplates.SelectedIndex];
                if (!lstSelected.Items.Contains(picked))
                {
                    lstSelected.Items.Add(picked);
                    lstSelected.SelectedIndex = lstSelected.Items.Count - 1;
                }
            };

            btnRemove.Click += (s, e) =>
            {
                if (lstSelected.SelectedIndex >= 0 && lstSelected.SelectedIndex < lstSelected.Items.Count)
                {
                    int idx = lstSelected.SelectedIndex;
                    lstSelected.Items.RemoveAt(idx);
                    if (lstSelected.Items.Count > 0)
                    {
                        lstSelected.SelectedIndex = Math.Min(idx, lstSelected.Items.Count - 1);
                    }
                }
            };

            grpFormats.Controls.AddRange(new Control[] { cmbTemplates, btnAdd, btnRemove, lstSelected });

            var btnOk = new Button { Text = "Renderizar", Left = 326, Top = 382, Width = 88, Height = 28, DialogResult = DialogResult.OK };
            var btnCancel = new Button { Text = "Cancelar", Left = 420, Top = 382, Width = 86, Height = 28, DialogResult = DialogResult.Cancel };

            form.Controls.AddRange(new Control[] { lblDir, txtDir, btnBrowse, lblPrefix, txtPrefix, grpScope, grpFormats, btnOk, btnCancel });
            form.AcceptButton = btnOk;
            form.CancelButton = btnCancel;

            if (form.ShowDialog() != DialogResult.OK)
            {
                return;
            }

            chosenDir = (txtDir.Text ?? "").Trim();
            chosenPrefix = SanitizeFileName(txtPrefix.Text, "lote");
            scope = rbRegions.Checked ? 2 : (rbSelection.Checked ? 1 : 0);
            foreach (object obj in lstSelected.Items)
            {
                if (obj is TemplateItem ti)
                {
                    chosenTemplates.Add(ti);
                }
            }
            if (chosenTemplates.Count == 0 && cmbTemplates.SelectedIndex >= 0 && cmbTemplates.SelectedIndex < allTemplates.Count)
            {
                chosenTemplates.Add(allTemplates[cmbTemplates.SelectedIndex]);
            }
        }

        if (chosenDir.Length == 0)
        {
            MessageBox.Show("Informe uma pasta de saída válida.", "Renderizar em lote", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }
        try
        {
            if (!Directory.Exists(chosenDir))
            {
                Directory.CreateDirectory(chosenDir);
            }
        }
        catch (Exception ex)
        {
            MessageBox.Show("Não foi possível criar a pasta de saída: " + ex.Message, "Renderizar em lote", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return;
        }

        var ranges = BuildRanges(vegas, scope);
        if (ranges.Count == 0)
        {
            MessageBox.Show("O trecho selecionado está vazio.", "Renderizar em lote", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }

        bool multiTemplate = chosenTemplates.Count > 1;
        var usedPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int okCount = 0;
        int failCount = 0;
        string firstError = "";

        foreach (RenderRange range in ranges)
        {
            foreach (TemplateItem tpl in chosenTemplates)
            {
                string tplSuffix = multiTemplate ? "_" + SanitizeFileName(tpl.Template.Name, "formato") : "";
                string ext = tpl.Ext.Trim().TrimStart('.');
                string outPath = UniqueOutputPath(chosenDir, chosenPrefix + range.Suffix + tplSuffix, ext, usedPaths);

                var args = new RenderArgs(vegas.Project)
                {
                    OutputFile = outPath,
                    Start = range.Start,
                    Length = range.Length,
                    RenderTemplate = tpl.Template,
                    UseSelection = false,
                };
                RenderStatus status = vegas.Render(args);
                if (status == RenderStatus.Complete)
                {
                    okCount++;
                }
                else
                {
                    failCount++;
                    if (firstError.Length == 0)
                    {
                        firstError = string.IsNullOrEmpty(vegas.LastRenderError) ? status.ToString() : vegas.LastRenderError;
                    }
                }
            }
        }

        if (failCount == 0)
        {
            vegas.ShowMessage(string.Format("Renderizar em lote: {0} arquivo(s) concluído(s) em '{1}'.", okCount, chosenDir));
        }
        else
        {
            vegas.ShowMessage(string.Format(
                "Renderizar em lote: {0} concluído(s), {1} falhou(aram). Primeiro erro: {2}",
                okCount,
                failCount,
                firstError));
        }
    }

    private static List<TemplateItem> CollectTemplates(Vegas vegas)
    {
        var list = new List<TemplateItem>();
        foreach (Renderer r in vegas.Renderers)
        {
            if (r == null)
            {
                continue;
            }
            foreach (RenderTemplate t in r.Templates)
            {
                if (t != null && t.IsValid())
                {
                    list.Add(new TemplateItem(t));
                }
            }
        }
        return list;
    }

    private static int DefaultTemplateIndex(List<TemplateItem> templates)
    {
        string preferredExt = OperatingSystem.IsWindows() ? "mp4" : "wav";
        for (int i = 0; i < templates.Count; i++)
        {
            if (string.Equals(templates[i].Ext, preferredExt, StringComparison.OrdinalIgnoreCase))
            {
                return i;
            }
        }
        return templates.Count > 0 ? 0 : -1;
    }

    private static int CountValidRegions(Project project)
    {
        int n = 0;
        foreach (ScriptPortal.Vegas.Region r in project.Regions)
        {
            if (r != null && r.Length > new Timecode())
            {
                n++;
            }
        }
        return n;
    }

    private static List<RenderRange> BuildRanges(Vegas vegas, int scope)
    {
        var list = new List<RenderRange>();
        if (scope == 1)
        {
            if (vegas.Transport.SelectionLength > new Timecode())
            {
                list.Add(new RenderRange
                {
                    Suffix = "_selecao",
                    Start = vegas.Transport.SelectionStart,
                    Length = vegas.Transport.SelectionLength,
                });
            }
            return list;
        }
        if (scope == 2)
        {
            var sorted = new List<ScriptPortal.Vegas.Region>();
            foreach (ScriptPortal.Vegas.Region r in vegas.Project.Regions)
            {
                if (r != null && r.Length > new Timecode())
                {
                    sorted.Add(r);
                }
            }
            sorted.Sort((a, b) => a.Position.CompareTo(b.Position));
            for (int i = 0; i < sorted.Count; i++)
            {
                var r = sorted[i];
                string label = SanitizeFileName(r.Label, "");
                string suffix = label.Length > 0
                    ? string.Format("_{0:D2}_{1}", i + 1, label)
                    : string.Format("_{0:D2}", i + 1);
                list.Add(new RenderRange
                {
                    Suffix = suffix,
                    Start = r.Position,
                    Length = r.Length,
                });
            }
            return list;
        }
        Timecode total = vegas.Project.Length;
        if (total > new Timecode())
        {
            list.Add(new RenderRange
            {
                Suffix = "",
                Start = new Timecode(),
                Length = total,
            });
        }
        return list;
    }

    private static string DefaultOutputDir(Project project)
    {
        if (!string.IsNullOrWhiteSpace(project.FilePath))
        {
            try
            {
                string dir = Path.GetDirectoryName(project.FilePath);
                if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir))
                {
                    return dir;
                }
            }
            catch
            {
            }
        }
        string videos = Environment.GetFolderPath(Environment.SpecialFolder.MyVideos);
        if (!string.IsNullOrEmpty(videos) && Directory.Exists(videos))
        {
            return videos;
        }
        string docs = Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments);
        if (!string.IsNullOrEmpty(docs) && Directory.Exists(docs))
        {
            return docs;
        }
        return Path.GetTempPath();
    }

    private static string DefaultPrefix(Project project, string fallback)
    {
        if (!string.IsNullOrWhiteSpace(project.FilePath))
        {
            try
            {
                string stem = Path.GetFileNameWithoutExtension(project.FilePath);
                string clean = SanitizeFileName(stem, "");
                if (clean.Length > 0)
                {
                    return clean;
                }
            }
            catch
            {
            }
        }
        return fallback;
    }

    private static string UniqueOutputPath(string dir, string baseName, string ext, HashSet<string> used)
    {
        string dotExt = string.IsNullOrEmpty(ext) ? "" : "." + ext;
        for (int n = 1; n < 10000; n++)
        {
            string stem = n == 1 ? baseName : baseName + "_" + n;
            string candidate = Path.Combine(dir, stem + dotExt);
            if (used.Add(candidate))
            {
                return candidate;
            }
        }
        return Path.Combine(dir, baseName + "_" + Guid.NewGuid().ToString("N").Substring(0, 8) + dotExt);
    }

    private static string SanitizeFileName(string raw, string fallback)
    {
        if (string.IsNullOrWhiteSpace(raw))
        {
            return fallback;
        }
        var invalid = new HashSet<char>(Path.GetInvalidFileNameChars());
        invalid.Add('/');
        invalid.Add('\\');
        invalid.Add(':');
        invalid.Add('*');
        invalid.Add('?');
        invalid.Add('"');
        invalid.Add('<');
        invalid.Add('>');
        invalid.Add('|');

        var sb = new StringBuilder(raw.Length);
        bool prevSpace = false;
        foreach (char ch in raw.Trim())
        {
            if (char.IsControl(ch) || invalid.Contains(ch))
            {
                if (!prevSpace && sb.Length > 0)
                {
                    sb.Append('_');
                    prevSpace = true;
                }
                continue;
            }
            if (char.IsWhiteSpace(ch))
            {
                if (!prevSpace && sb.Length > 0)
                {
                    sb.Append(' ');
                    prevSpace = true;
                }
            }
            else
            {
                sb.Append(ch);
                prevSpace = false;
            }
            if (sb.Length >= 60)
            {
                break;
            }
        }
        string clean = sb.ToString().Trim(' ', '.', '_');
        return clean.Length > 0 ? clean : fallback;
    }
}
