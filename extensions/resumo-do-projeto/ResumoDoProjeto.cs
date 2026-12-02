// Resumo do projeto
// -----------------
// Extensão que vem com o Neoveg. Abre uma janela com o resumo do projeto:
// duração, trilhas, eventos, marcadores, arquivos usados e mídia offline. A
// janela se atualiza sozinha quando a timeline muda (eventos do VEGAS).
//
// Licença: MIT OR Apache-2.0. Obra original dos contribuidores do Neoveg.

using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Windows.Forms;
using ScriptPortal.Vegas;

public class ResumoDoProjeto : ICustomCommandModule
{
    private Vegas vegas;
    private Painel painel;

    public void InitializeModule(Vegas v)
    {
        vegas = v;
        EventHandler refresh = (s, e) => painel?.Atualizar();
        v.ProjectOpened += refresh;
        v.TrackCountChanged += refresh;
        v.TrackEventCountChanged += refresh;
        v.TrackEventTimeChanged += refresh;
        v.MarkersChanged += refresh;
        v.MediaPoolChanged += refresh;
    }

    public System.Collections.ICollection GetCustomCommands()
    {
        var cmd = new CustomCommand(CommandCategory.View, "ResumoDoProjeto");
        cmd.DisplayName = "Resumo do projeto";
        cmd.Invoked += (s, e) =>
        {
            if (painel == null || painel.IsDisposed)
            {
                painel = new Painel(vegas);
                painel.Closed += (a, b) => painel = null;
            }
            painel.Atualizar();
            vegas.LoadDockView(painel);
        };
        return new CustomCommand[] { cmd };
    }

    internal static string Texto(Project p)
    {
        int video = 0, audio = 0, eventos = 0;
        double fim = 0;
        var arquivos = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var offline = new List<string>();
        foreach (Track t in p.Tracks)
        {
            if (t.IsVideo())
            {
                video++;
            }
            else
            {
                audio++;
            }
            foreach (TrackEvent ev in t.Events)
            {
                eventos++;
                fim = Math.Max(fim, ev.End.ToMilliseconds());
                Media m = ev.ActiveTake?.Media;
                if (m != null && !string.IsNullOrEmpty(m.FilePath) && arquivos.Add(m.FilePath) && m.IsOffline())
                {
                    offline.Add(Path.GetFileName(m.FilePath));
                }
            }
        }
        var sb = new StringBuilder();
        sb.Append("Projeto: ").Append(string.IsNullOrEmpty(p.FilePath) ? "(não salvo)" : Path.GetFileName(p.FilePath)).Append("\r\n");
        sb.Append("Duração: ").Append(Clock(fim)).Append("\r\n");
        sb.Append("Trilhas: ").Append(video).Append(" de vídeo, ").Append(audio).Append(" de áudio\r\n");
        sb.Append("Eventos: ").Append(eventos).Append("\r\n");
        sb.Append("Marcadores: ").Append(p.Markers.Count).Append("\r\n");
        sb.Append("Arquivos usados: ").Append(arquivos.Count).Append("\r\n");
        sb.Append("Mídia offline: ").Append(offline.Count).Append("\r\n");
        foreach (var f in offline)
        {
            sb.Append("  - ").Append(f).Append("\r\n");
        }
        return sb.ToString();
    }

    internal static string Clock(double ms)
    {
        long t = (long)Math.Max(0, Math.Floor(ms / 1000.0));
        return string.Format("{0}:{1:00}:{2:00}", t / 3600, t / 60 % 60, t % 60);
    }

    private sealed class Painel : DockableControl
    {
        private readonly Vegas vegas;
        private readonly TextBox caixa;

        public Painel(Vegas v) : base("ResumoDoProjeto")
        {
            vegas = v;
            DisplayName = "Resumo do projeto";
            DefaultFloatingSize = new System.Drawing.Size(360, 240);
            caixa = new TextBox
            {
                Multiline = true,
                ReadOnly = true,
                Dock = DockStyle.Fill,
                ScrollBars = ScrollBars.Vertical,
            };
            Controls.Add(caixa);
        }

        public void Atualizar()
        {
            if (!IsDisposed)
            {
                caixa.Text = Texto(vegas.Project);
            }
        }
    }
}
