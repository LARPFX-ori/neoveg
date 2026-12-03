// Script de fábrica do Neoveg — Remover timecode das mídias.
// Licença: MIT OR Apache-2.0 (obra original em sala limpa).
//
// Remove o efeito nativo "Timecode" de todas as mídias do MediaPool em um
// único passo de Desfazer.

using System;
using ScriptPortal.Vegas;

public class EntryPoint
{
    private const string TimecodeId = "Timecode";

    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        int removedEffects = 0;
        int affectedMedia = 0;
        using (new UndoBlock("Remover timecode das mídias"))
        {
            foreach (Media media in vegas.Project.MediaPool)
            {
                if (media == null || media is Subclip || media.Effects == null)
                {
                    continue;
                }
                int before = removedEffects;
                for (int i = media.Effects.Count - 1; i >= 0; i--)
                {
                    Effect fx = media.Effects[i];
                    if (fx?.PlugIn != null
                        && string.Equals(fx.PlugIn.UniqueID, TimecodeId, StringComparison.OrdinalIgnoreCase))
                    {
                        media.Effects.RemoveAt(i);
                        removedEffects++;
                    }
                }
                if (removedEffects > before)
                {
                    affectedMedia++;
                }
            }
        }

        if (removedEffects == 0)
        {
            vegas.ShowMessage("Remover timecode: nenhum efeito Timecode encontrado nas mídias do projeto.");
        }
        else
        {
            vegas.ShowMessage(string.Format(
                "Remover timecode: {0} efeito(s) removido(s) de {1} mídia(s).",
                removedEffects,
                affectedMedia));
        }
    }
}
