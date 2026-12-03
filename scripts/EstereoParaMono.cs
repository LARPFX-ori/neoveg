// Script de fábrica do Neoveg — Estéreo para mono.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Divide eventos de áudio estéreo em dois eventos mono pareados (canal esquerdo
// na trilha original e canal direito em uma nova trilha logo abaixo), agrupados
// para que permaneçam sincronizados na edição.
// Se houver eventos de áudio selecionados, atua apenas na seleção; caso
// contrário, em todos os eventos de áudio do projeto.

using System;
using System.Collections.Generic;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        bool onlySelected = HasSelectedAudioEvents(vegas.Project);
        var byTrack = new List<KeyValuePair<AudioTrack, List<AudioEvent>>>();

        foreach (Track tr in vegas.Project.Tracks)
        {
            if (!(tr is AudioTrack audioTrack))
            {
                continue;
            }
            var list = new List<AudioEvent>();
            foreach (TrackEvent ev in audioTrack.Events)
            {
                if (!(ev is AudioEvent ae))
                {
                    continue;
                }
                if (onlySelected && !ae.Selected)
                {
                    continue;
                }
                if (ae.Takes.Count == 0)
                {
                    continue;
                }
                list.Add(ae);
            }
            if (list.Count > 0)
            {
                byTrack.Add(new KeyValuePair<AudioTrack, List<AudioEvent>>(audioTrack, list));
            }
        }

        if (byTrack.Count == 0)
        {
            vegas.ShowMessage("Estéreo para mono: nenhum evento de áudio encontrado.");
            return;
        }

        int converted = 0;
        using (new UndoBlock("Estéreo para mono"))
        {
            foreach (var entry in byTrack)
            {
                AudioTrack leftTrack = entry.Key;
                int insertAt = vegas.Project.Tracks.IndexOf(leftTrack) + 1;
                string baseName = string.IsNullOrWhiteSpace(leftTrack.Name) ? "Áudio" : leftTrack.Name.Trim();
                var rightTrack = new AudioTrack { Name = baseName + " (Dir)" };
                vegas.Project.Tracks.Insert(insertAt, rightTrack);

                foreach (AudioEvent leftEv in entry.Value)
                {
                    leftEv.Channels = ChannelRemapping.DisableRight;
                    var rightEv = (AudioEvent)leftEv.Copy(rightTrack, leftEv.Start);
                    rightEv.Channels = ChannelRemapping.DisableLeft;
                    rightEv.Selected = leftEv.Selected;

                    if (leftEv.IsGrouped)
                    {
                        leftEv.Group.Add(rightEv);
                    }
                    else
                    {
                        var grp = new TrackEventGroup(vegas.Project);
                        vegas.Project.TrackEventGroups.Add(grp);
                        grp.Add(leftEv);
                        grp.Add(rightEv);
                    }
                    converted++;
                }
            }
        }

        vegas.ShowMessage(string.Format(
            "Estéreo para mono: {0} evento(s) dividido(s) em canal esquerdo e direito.",
            converted));
    }

    private static bool HasSelectedAudioEvents(Project project)
    {
        foreach (Track tr in project.Tracks)
        {
            if (tr == null || !tr.IsAudio())
            {
                continue;
            }
            foreach (TrackEvent ev in tr.Events)
            {
                if (ev != null && ev.Selected)
                {
                    return true;
                }
            }
        }
        return false;
    }
}
