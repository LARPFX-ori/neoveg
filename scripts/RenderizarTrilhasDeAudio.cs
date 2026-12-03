// Script de fábrica do Neoveg — Renderizar trilhas de áudio (stems).
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Exporta cada trilha de áudio do projeto para um arquivo separado, isolando
// uma trilha por vez e restaurando integralmente os estados de Mute/Solo ao
// final (inclusive em caso de erro). Compatível com o Windows Forms real e com
// a camada de formulários do Neoveg (Linux e macOS).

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

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        var audioTracks = new List<AudioTrack>();
        foreach (Track tr in vegas.Project.Tracks)
        {
            if (tr is AudioTrack at)
            {
                audioTracks.Add(at);
            }
        }
        if (audioTracks.Count == 0)
        {
            MessageBox.Show(
                "O projeto não possui trilhas de áudio.",
                "Renderizar trilhas de áudio",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        Timecode projectLen = vegas.Project.Length;
        if (projectLen <= new Timecode())
        {
            MessageBox.Show(
                "A linha do tempo está vazia; não há nada para renderizar.",
                "Renderizar trilhas de áudio",
                MessageBoxButtons.OK,
                MessageBoxIcon.Information);
            return;
        }

        var audioTemplates = CollectAudioTemplates(vegas);
        if (audioTemplates.Count == 0)
        {
            MessageBox.Show(
                "Nenhum formato de áudio disponível para renderização.",
                "Renderizar trilhas de áudio",
                MessageBoxButtons.OK,
                MessageBoxIcon.Warning);
            return;
        }

        string defaultDir = DefaultOutputDir(vegas.Project);
        string defaultPrefix = DefaultPrefix(vegas.Project, "stem");
        bool hasSelection = vegas.Transport.SelectionLength > new Timecode();

        string chosenDir;
        string chosenPrefix;
        TemplateItem chosenTemplate;
        bool useSelection;
        bool skipMuted;
        bool skipEmpty;

        using (var form = new Form())
        {
            form.Text = "Renderizar trilhas de áudio";
            form.ClientSize = new Size(500, 286);
            form.FormBorderStyle = FormBorderStyle.FixedDialog;
            form.StartPosition = FormStartPosition.CenterScreen;
            form.MaximizeBox = false;
            form.MinimizeBox = false;

            var lblDir = new Label { Text = "Pasta de saída:", Left = 14, Top = 14, Width = 140, Height = 20 };
            var txtDir = new TextBox { Text = defaultDir, Left = 14, Top = 36, Width = 378, Height = 24 };
            var btnBrowse = new Button { Text = "Procurar...", Left = 400, Top = 35, Width = 86, Height = 26 };
            btnBrowse.Click += (s, e) =>
            {
                using (var dlg = new FolderBrowserDialog())
                {
                    dlg.Description = "Escolha a pasta de saída dos stems";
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
            var txtPrefix = new TextBox { Text = defaultPrefix, Left = 14, Top = 90, Width = 472, Height = 24 };

            var lblFormat = new Label { Text = "Formato de áudio:", Left = 14, Top = 122, Width = 160, Height = 20 };
            var cmbFormat = new ComboBox
            {
                Left = 14,
                Top = 144,
                Width = 472,
                Height = 24,
                DropDownStyle = ComboBoxStyle.DropDownList,
            };
            foreach (var item in audioTemplates)
            {
                cmbFormat.Items.Add(item);
            }
            cmbFormat.SelectedIndex = DefaultAudioTemplateIndex(audioTemplates);

            var chkSelection = new CheckBox
            {
                Text = "Renderizar apenas a seleção de tempo",
                Left = 14,
                Top = 178,
                Width = 460,
                Height = 22,
                Enabled = hasSelection,
            };
            var chkSkipMuted = new CheckBox
            {
                Text = "Ignorar trilhas mudas",
                Left = 14,
                Top = 202,
                Width = 460,
                Height = 22,
                Checked = true,
            };
            var chkSkipEmpty = new CheckBox
            {
                Text = "Ignorar trilhas sem eventos",
                Left = 14,
                Top = 226,
                Width = 460,
                Height = 22,
                Checked = true,
            };

            var btnOk = new Button { Text = "Renderizar", Left = 306, Top = 250, Width = 88, Height = 28, DialogResult = DialogResult.OK };
            var btnCancel = new Button { Text = "Cancelar", Left = 400, Top = 250, Width = 86, Height = 28, DialogResult = DialogResult.Cancel };

            form.Controls.AddRange(new Control[]
            {
                lblDir, txtDir, btnBrowse,
                lblPrefix, txtPrefix,
                lblFormat, cmbFormat,
                chkSelection, chkSkipMuted, chkSkipEmpty,
                btnOk, btnCancel,
            });
            form.AcceptButton = btnOk;
            form.CancelButton = btnCancel;

            if (form.ShowDialog() != DialogResult.OK)
            {
                return;
            }

            chosenDir = (txtDir.Text ?? "").Trim();
            chosenPrefix = SanitizeFileName(txtPrefix.Text, "stem");
            int fmtIdx = cmbFormat.SelectedIndex >= 0 && cmbFormat.SelectedIndex < audioTemplates.Count ? cmbFormat.SelectedIndex : 0;
            chosenTemplate = audioTemplates[fmtIdx];
            useSelection = chkSelection.Checked && hasSelection;
            skipMuted = chkSkipMuted.Checked;
            skipEmpty = chkSkipEmpty.Checked;
        }

        if (chosenDir.Length == 0)
        {
            MessageBox.Show("Informe uma pasta de saída válida.", "Renderizar trilhas de áudio", MessageBoxButtons.OK, MessageBoxIcon.Warning);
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
            MessageBox.Show("Não foi possível criar a pasta de saída: " + ex.Message, "Renderizar trilhas de áudio", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return;
        }

        Timecode start = useSelection ? vegas.Transport.SelectionStart : new Timecode();
        Timecode length = useSelection ? vegas.Transport.SelectionLength : projectLen;
        if (length <= new Timecode())
        {
            MessageBox.Show("O trecho selecionado está vazio.", "Renderizar trilhas de áudio", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            return;
        }

        // Guarda o estado original de Mute/Solo de todas as trilhas para
        // restaurar no finally (evita alterar o projeto após renderizar).
        var savedMute = new bool[vegas.Project.Tracks.Count];
        var savedSolo = new bool[vegas.Project.Tracks.Count];
        for (int i = 0; i < vegas.Project.Tracks.Count; i++)
        {
            Track tr = vegas.Project.Tracks[i];
            if (tr != null)
            {
                savedMute[i] = tr.Mute;
                savedSolo[i] = tr.Solo;
            }
        }

        var usedPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        string ext = chosenTemplate.Ext.Trim().TrimStart('.');
        int okCount = 0;
        int failCount = 0;
        int skippedCount = 0;
        string firstError = "";

        try
        {
            foreach (AudioTrack at in audioTracks)
            {
                at.Mute = true;
                at.Solo = false;
            }

            int audioNumber = 0;
            for (int i = 0; i < vegas.Project.Tracks.Count; i++)
            {
                if (!(vegas.Project.Tracks[i] is AudioTrack at))
                {
                    continue;
                }
                audioNumber++;
                if ((skipMuted && savedMute[i]) || (skipEmpty && at.Events.Count == 0))
                {
                    skippedCount++;
                    continue;
                }

                at.Mute = false;
                string trackSlug = SanitizeFileName(at.Name, "audio_" + audioNumber);
                string baseName = string.Format("{0}_{1:D2}_{2}", chosenPrefix, audioNumber, trackSlug);
                string outPath = UniqueOutputPath(chosenDir, baseName, ext, usedPaths);

                var args = new RenderArgs(vegas.Project)
                {
                    OutputFile = outPath,
                    Start = start,
                    Length = length,
                    RenderTemplate = chosenTemplate.Template,
                    UseSelection = false,
                };
                RenderStatus status = vegas.Render(args);
                at.Mute = true;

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
        finally
        {
            for (int i = 0; i < vegas.Project.Tracks.Count && i < savedMute.Length; i++)
            {
                Track tr = vegas.Project.Tracks[i];
                if (tr != null)
                {
                    tr.Mute = savedMute[i];
                    tr.Solo = savedSolo[i];
                }
            }
        }

        if (okCount == 0 && failCount == 0)
        {
            vegas.ShowMessage("Renderizar trilhas de áudio: nenhuma trilha elegível para exportar.");
        }
        else if (failCount == 0)
        {
            vegas.ShowMessage(string.Format(
                "Renderizar trilhas de áudio: {0} trilha(s) exportada(s) em '{1}' ({2} ignorada(s)).",
                okCount,
                chosenDir,
                skippedCount));
        }
        else
        {
            vegas.ShowMessage(string.Format(
                "Renderizar trilhas de áudio: {0} concluída(s), {1} falhou(aram). Primeiro erro: {2}",
                okCount,
                failCount,
                firstError));
        }
    }

    private static List<TemplateItem> CollectAudioTemplates(Vegas vegas)
    {
        var audioOnly = new List<TemplateItem>();
        var all = new List<TemplateItem>();
        foreach (Renderer r in vegas.Renderers)
        {
            if (r == null)
            {
                continue;
            }
            foreach (RenderTemplate t in r.Templates)
            {
                if (t == null || !t.IsValid())
                {
                    continue;
                }
                var item = new TemplateItem(t);
                all.Add(item);
                if (t.VideoStreamCount == 0 && t.AudioStreamCount > 0)
                {
                    audioOnly.Add(item);
                }
            }
        }
        return audioOnly.Count > 0 ? audioOnly : all;
    }

    private static int DefaultAudioTemplateIndex(List<TemplateItem> templates)
    {
        for (int i = 0; i < templates.Count; i++)
        {
            if (string.Equals(templates[i].Ext, "wav", StringComparison.OrdinalIgnoreCase))
            {
                return i;
            }
        }
        return templates.Count > 0 ? 0 : -1;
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
        string music = Environment.GetFolderPath(Environment.SpecialFolder.MyMusic);
        if (!string.IsNullOrEmpty(music) && Directory.Exists(music))
        {
            return music;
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
