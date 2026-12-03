# Guia de Desenvolvimento de Scripts e Extensões do Neoveg

Este guia explica como criar, testar, depurar e publicar **scripts C#** e **extensões** para o **Neoveg** usando a ponte `ScriptPortal.Vegas` em sala limpa.

---

## 1. Scripts vs. Extensões

O Neoveg oferece dois modelos de automação em C#/.NET:

| Característica | Script (`.cs` ou `.dll`) | Extensão (`ICustomCommandModule`) |
|---|---|---|
| **Como é acionado** | Sob demanda pelo usuário (*Ferramentas → Scripts*, *Ferramentas → Executar script (.cs/.dll)...* ou CLI `--run-script`) | Carregada em segundo plano; registra comandos em *Ferramentas → Extensões* (e reage a eventos do projeto) |
| **Ponto de entrada** | `EntryPoint.FromVegas(Vegas vegas)` (ou `Main()`) | Classe pública com construtor vazio implementando `ICustomCommandModule` |
| **Estado entre chamadas** | Execução pontual (sem estado persistente em memória) | Permanece carregada na sessão; pode abrir painéis `DockableControl` e assinar eventos do `Vegas` |
| **Desfazer / Refazer** | Toda execução bem-sucedida gera **1 passo atômico** de Desfazer | Cada invocação de comando (ou sincronização de janela) gera **1 passo atômico** de Desfazer |
| **Onde colocar localmente** | Pasta `scripts/` (menu *Ferramentas → Scripts → Abrir pasta de scripts*) | Pasta `extensions/` (menu *Ferramentas → Extensões → Abrir pasta de extensões*) |
| **Formato de código-fonte** | Um único arquivo `.cs` | Subpasta `extensions/<id>/` com `extensao.json` + um ou mais `.cs` |

### Onde ficam as pastas de dados

- **Pacote portátil (`dist/`):** `scripts/`, `extensions/` e `loja/` ficam ao lado do executável `neoveg` (`neoveg.exe`).
- **Neoveg instalado:** os scripts e extensões de fábrica acompanham a instalação; arquivos do usuário e pacotes da Loja ficam em `%APPDATA%\Neoveg` (Windows) ou `~/.local/share/Neoveg` (Linux).

---

## 2. Runtime `.NET 10` e Compilador C# Embutido (`csc.dll`)

O Neoveg fixa o ambiente gerenciado no **.NET 10** (LTS até novembro de 2028) e empacota o runtime junto com o compilador C# **Roslyn (`csc.dll`)** em `dotnet/` e `dotnet/roslyn/`:

- **Zero dependência de SDK para o usuário final:** os pacotes portáteis e instaladores já trazem o runtime `.NET 10` e o `csc.dll`. Compilar um script `.cs` ou uma extensão em código-fonte não precisa de `dotnet build`, MSBuild nem acesso à internet.
- **Carregamento sob demanda:** o host `.NET` (`netcorehost` / `hostfxr`) só é inicializado quando o usuário executa um script ou quando há extensões instaladas.
- **Ordem de descoberta:** o Neoveg prioriza a pasta `dotnet/` embutida ao lado do executável; em builds de desenvolvimento locais, recua automaticamente para uma instalação local do `.NET 10` no sistema.
- **Compilação de `.dll`s externas:** se você preferir distribuir uma `.dll` pré-compilada, direcione o projeto para `<TargetFramework>net10.0</TargetFramework>` (ou `net10.0-windows` quando usar recursos exclusivos do Windows) e referencie a ponte `ScriptPortal.Vegas`. Para a **Loja de scripts**, porém, envie sempre código-fonte `.cs` (a loja não distribui `.dll`s binárias).
- **Compatibilidade com scripts legados do VEGAS Pro:**
  - Scripts `.cs` escritos para o VEGAS Pro 13 ou anterior (`using Sony.Vegas;`) têm o namespace reescrito automaticamente para `ScriptPortal.Vegas` antes da compilação (sem alterar comentários nem literais de string).
  - Assemblies `.dll` compilados contra `ScriptPortal.Vegas.dll` (VEGAS Pro 14+, incluindo .NET Framework 4.8) carregam em `AssemblyLoadContext` isolado com o nome de assembly `ScriptPortal.Vegas`, e fora do Windows referências a `System.Windows.Forms` são direcionadas à camada própria `WinFormsNeoveg`.
  - Assemblies `.dll` compilados contra `Sony.Vegas` (VEGAS 13 ou anterior) ou que dependam de APIs removidas do .NET moderno (como `BinaryFormatter`) retornam uma mensagem de erro explicativa sem derrubar o editor.

---

## 3. Escrevendo seu Primeiro Script (`.cs`)

Um script simples precisa apenas de `using ScriptPortal.Vegas;` e de um método `FromVegas(Vegas vegas)` na classe `EntryPoint`:

```csharp
// Licença: MIT OR Apache-2.0
using System;
using ScriptPortal.Vegas;

public class EntryPoint
{
    public void FromVegas(Vegas vegas)
    {
        if (vegas == null || vegas.Project == null)
        {
            return;
        }

        int marcados = 0;
        using (new UndoBlock("Marcar início de eventos selecionados"))
        {
            foreach (Track trilha in vegas.Project.Tracks)
            {
                foreach (TrackEvent ev in trilha.Events)
                {
                    if (!ev.Selected)
                    {
                        continue;
                    }
                    string nome = string.IsNullOrWhiteSpace(ev.Name) ? "Evento" : ev.Name;
                    vegas.Project.Markers.Add(new Marker(ev.Start, nome));
                    marcados++;
                }
            }
        }

        vegas.ShowMessage(marcados == 0
            ? "Nenhum evento selecionado."
            : string.Format("{0} marcador(es) criado(s).", marcados));
    }
}
```

### Como executar e testar

- **Pela interface:** salve o arquivo em `scripts/MeuScript.cs` e execute em *Ferramentas → Scripts → MeuScript*, ou escolha qualquer arquivo em *Ferramentas → Executar script (.cs/.dll)...*.
- **Pela linha de comando (headless):**

```bash
neoveg --run-script scripts/MeuScript.cs projeto_entrada.neoveg projeto_saida.neoveg
```

### Atomicidade e segurança

- O Neoveg entrega um snapshot completo do projeto ao script e aplica as alterações somente se o script terminar **sem exceções** e com todos os dados válidos.
- Se um script lançar exceção ou gerar valores inválidos (como duração zero/negativa, `NaN`/`Infinity`, take sem mídia ou evento duplicado em duas trilhas), **nenhuma alteração entra no projeto** e nenhum passo de Desfazer é criado.
- Scripts que apenas leem o projeto (sem alterar trilhas, eventos, efeitos, marcadores ou regiões) não criam passo de Desfazer.
- Envolva mutações em `using (new UndoBlock("Descrição"))` para manter portabilidade com o VEGAS Pro e documentar a intenção da ação.

---

## 4. Escrevendo sua Primeira Extensão (`ICustomCommandModule`)

Extensões em código-fonte ficam em uma subpasta dentro de `extensions/` (ex.: `extensions/meu-painel/`) contendo um manifesto `extensao.json` (formato `1`) e os arquivos `.cs`:

**`extensions/meu-painel/extensao.json`**

```json
{
  "formato": 1,
  "fontes": ["MeuPainel.cs"]
}
```

**`extensions/meu-painel/MeuPainel.cs`**

```csharp
using System;
using System.Collections;
using ScriptPortal.Vegas;

public class MinhaExtensao : ICustomCommandModule
{
    private Vegas vegas;

    public void InitializeModule(Vegas v)
    {
        vegas = v;
        v.ProjectOpened += (s, e) => { /* reage à abertura de projeto */ };
    }

    public ICollection GetCustomCommands()
    {
        var cmd = new CustomCommand(CommandCategory.Tools, "ContarEventos");
        cmd.DisplayName = "Contar eventos do projeto";
        cmd.Invoked += (s, e) =>
        {
            int total = 0;
            foreach (Track t in vegas.Project.Tracks)
            {
                total += t.Events.Count;
            }
            vegas.ShowMessage(string.Format(
                "O projeto tem {0} trilha(s) e {1} evento(s).",
                vegas.Project.Tracks.Count,
                total));
        };
        return new CustomCommand[] { cmd };
    }
}
```

### Comandos, submenus e painéis `DockableControl`

- **Categorias (`CommandCategory`):** `File`, `Edit`, `View`, `Insert`, `Tools`, `Options`, `Help`. Os comandos registrados aparecem em *Ferramentas → Extensões*, respeitando subcomandos adicionados em `cmd.Children`.
- **Recarga:** clique em *Ferramentas → Extensões → Recarregar extensões* após editar um `.cs`; o Neoveg recompila automaticamente quando o manifesto ou os arquivos-fonte mudam (com cache de compilação por hash).
- **Janelas de extensão (`DockableControl`):** derive de `DockableControl`, defina `DisplayName` e `DefaultFloatingSize` e abra com `vegas.LoadDockView(controle)` (ou traga à frente com `vegas.ActivateDockView(internalName)`). Veja um exemplo real em [`extensions/resumo-do-projeto/ResumoDoProjeto.cs`](../extensions/resumo-do-projeto/ResumoDoProjeto.cs).
- **Eventos do `Vegas` entregues às extensões:**
  - Projeto e aplicativo: `ProjectOpening`, `ProjectOpened`, `ProjectClosed`, `AppInitialized`, `AppActivated`, `AppDeactivate`.
  - Renderização: `RenderStarted`, `RenderProgress`, `RenderFinished`.
  - Timeline e mídia: `TrackCountChanged`, `TrackStateChanged`, `TrackEventCountChanged`, `TrackEventStateChanged`, `TrackEventTimeChanged`, `TrackEventDataChanged`, `TrackSelectionChanged`, `MarkersChanged`, `MediaPoolChanged`.
  - Se o usuário editar o projeto enquanto uma janela de extensão tenta sincronizar alterações concorrentes, o Neoveg preserva as edições do usuário sem gerar conflito silencioso.

---

## 5. Referência da API `ScriptPortal.Vegas` no Neoveg

A ponte (Protocolo `6`) implementa em sala limpa os tipos e membros documentados na *VEGAS Pro Scripting API Summary*.

### Tempo exato (`Timecode`)

Todo cálculo de tempo no Neoveg usa **ticks inteiros exatos** (`1_411_200_000` ticks por segundo, múltiplo exato das taxas de quadros e taxas de áudio padrão):

- Construtores e fábricas: `new Timecode()`, `Timecode.FromSeconds(double)`, `Timecode.FromMilliseconds(double)`, `Timecode.FromFrames(long)`, `Timecode.FromNanos(long)`.
- Propriedades e métodos: `Milliseconds`, `ToMilliseconds()`, `Nanos`, `FrameCount`, `FrameRate`, `ToString()`.
- Operadores e comparação: `+`, `-`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `CompareTo`.

### Aplicação e Transporte (`Vegas`, `TransportControl`)

- `Vegas.Project`: projeto aberto.
- `Vegas.Transport`: `CursorPosition`, `SelectionStart`, `SelectionLength` (`Vegas.Cursor` é atalho para `Transport.CursorPosition`).
- `Vegas.VideoFX`, `Vegas.AudioFX`, `Vegas.PlugIns`: árvores de `PlugInNode` com `FindChildByName(string)` e `FindChildByUniqueID(string)` (efeitos nativos e plug-ins externos OFX/VST3 descobertos).
- `Vegas.Renderers`: lista de `Renderer` agrupados por extensão (`FindByFileExtension`, `FindByName`, `FindByRendererID`), cada um com `Templates` (`RenderTemplate`: `Name`, `TemplateID`, `Renderer`, `VideoStreamCount`, `AudioStreamCount`, `FileExtensions`).
- `Vegas.Render(RenderArgs)`: renderiza `OutputFile` usando `RenderTemplate`, `Start`/`Length` ou `UseSelection = true`, devolvendo `RenderStatus` (`Complete`, `Canceled`, `Failed`, `Unknown`) e preenchendo `Vegas.LastRenderError` em caso de falha. Alterações de `Mute`/`Solo` feitas pelo script nas trilhas existentes antes de chamar `Render` são respeitadas imediatamente.
- `Vegas.SaveProject()`, `Vegas.SaveProjectDialog(defaultPath)`.
- `Vegas.RunCommand(string commandId)`: despacha qualquer comando da Tabela Única do Neoveg (liste todos os IDs com `neoveg --list-commands`).
- `Vegas.ShowMessage(string)`: exibe a mensagem na barra de status / resumo da execução.
- `Vegas.LoadDockView(DockableControl)` / `Vegas.ActivateDockView(string)`.

### Projeto, Mídia e Takes

- `Project`: `Tracks`, `Video` (`Width`, `Height`, `FrameRate`, `PixelAspectRatio`), `Audio` (`SampleRate`), `FilePath`, `Length` (fim do último evento), `Markers`, `CommandMarkers`, `Regions`, `TrackEventGroups` (alias `Groups`), `AudioBuses`, `MediaPool`, `AddVideoTrack(name)`, `AddAudioTrack(name)`, `AddAudioBus(name)`, `AddMarker(seconds, label)`.
- `MediaPool`: iterável (`foreach (Media m in project.MediaPool)`), `Count`, `Find(path)`, `Contains(path)`, `AddMedia(path)`.
- `Media`: `FilePath`, `KeyString`, `Title`, `Length`, `Streams`, **`Effects`** (cadeia de efeitos da mídia — ex.: `Timecode`), `HasVideo()`, `HasAudio()`, `IsGenerated()`, `IsOffline()`, `GetVideoStreamByIndex(0)`, `GetAudioStreamByIndex(0)`, `ReplaceWith(Media)`. `new Media(path)` e `Media.CreateInstance(project, path)` localizam ou importam a mídia automaticamente.
- `VideoStream` / `AudioStream`: `Parent`, `MediaType`, `Index`, `Length`, `Width`, `Height`, `FrameRate`.
- `Subclip`: `new Subclip(path, start, length, reverse, name)` — pode ser usado como `Take` (inclusive invertido com `reverse: true`).
- `Take` / `Takes`: `Media`, `MediaStream`, `MediaPath`, `Name`, `Offset`, `Length`, `AvailableLength`, `IsActive`, `Index`.

### Trilhas, Eventos, Áudio e Pan/Crop

- `Track` (`VideoTrack`, `AudioTrack`): `Index`, `Name`, `Mute`, `Solo`, `Selected`, `Events`, `Effects`, `Envelopes`, `IsVideo()`, `IsAudio()`, `IsValid()`.
  - `VideoTrack.AddVideoEvent(start, length)` e `AudioTrack.AddAudioEvent(start, length)` (lembre-se de adicionar pelo menos um `Take` via `AddTake`).
- `TrackEvent`: `Name`, `Start`, `Length`, `End`, `Mute`, `Locked`, `Selected`, `FadeIn.Length`, `FadeOut.Length`, `Track` (permite mover entre trilhas do mesmo tipo), `PlaybackRate` (`0 < r <= 4.0`), `AdjustPlaybackRate(rate, adjustLength)`, `Split(offset)`, `Copy(destination, start)`, `Takes`, `ActiveTake`, `AddTake(...)`, `Effects`, `Envelopes`, `Group`, `IsGrouped`.
- `AudioEvent.Channels` (`ChannelRemapping`): `None` (estéreo normal), `LeftOnly`, `RightOnly`, `Combine`, `Swap`, `MuteLeft`, `MuteRight` — aplicados diretamente no `Mixer`.
- `VideoEvent`:
  - `MaintainAspectRatio` (`bool`): corresponde à opção de manter proporção do evento.
  - `VideoMotion`: `ScaleToFill` (`bool`) e `Keyframes` (`VideoMotionKeyframes`).
  - `VideoMotionKeyframe`: `Position`, `Bounds` (`VideoMotionBounds`: `TopLeft`, `TopRight`, `BottomRight`, `BottomLeft`, `Width`, `Height`), `Center` (`VideoMotionVertex`), `Rotation` (radianos), `Smoothness` (`0..100`), `Type` (`VideoKeyframeType`: `Linear`, `Fast`, `Slow`, `Smooth`, `Sharp`, `Hold`), `MoveBy(VideoMotionVertex)`, `ScaleBy(VideoMotionVertex)`, `RotateBy(double radians)`.

### Efeitos (`Effects`, `OFXEffect`) e Envelopes

- `Effects`: disponível em `Media.Effects`, `Track.Effects`, `VideoEvent.Effects` e `AudioEvent.Effects`. Aceita `Add(new Effect(plugInNode))`, `AddEffect(plugInNode)`, `RemoveAt(i)` e reordenação.
- `Effect`: `PlugIn`, `Description`, `Bypass`, `Preset`, `Parameters` (`EffectParameter`: `Name`, `Value`, `Min`, `Max`, `DefaultValue`), `Keyframes` (`EffectKeyframe`), `IsOFX`, `OFXEffect`.
- `OFXEffect` / `OFXParameter`: acesso tipado com quadros-chave para efeitos nativos de vídeo e plug-ins OFX (`OFXDoubleParameter`, `OFXIntegerParameter`, `OFXBooleanParameter`, `OFXChoiceParameter`, `OFXDouble2DParameter`, `OFXDouble3DParameter`, `OFXInteger2DParameter`, `OFXInteger3DParameter`, `OFXRGBParameter`, `OFXRGBAParameter`).
- **Efeito nativo `Timecode`:** disponível em `vegas.VideoFX.FindChildByUniqueID("Timecode")`; quando aplicado em `Media.Effects`, renderiza o timecode SMPTE da mídia de origem sobre o quadro.
- `Envelopes` / `Envelope`: disponível em trilhas e eventos (`HasEnvelope`, `FindByType`, `Points`, `ValueAt(Timecode)`). Tipos suportados no motor: `Volume` e `Pan` (áudio), `Composite`, `FadeToColor`, `Velocity` e `MotionBlur` (vídeo). Curvas (`CurveType`): `Linear`, `Fast`, `Slow`, `Smooth`, `Sharp`, `None` (Hold).

### Marcadores, Regiões, Grupos e Legendas Fechadas (`CommandMarkers`)

- `Project.Markers`: `Marker(Timecode position, string label)`.
- `Project.Regions`: `Region(Timecode position, Timecode length, string label)` com `End`.
- `Project.TrackEventGroups` (`TrackEventGroup`): agrupa eventos (`var g = new TrackEventGroup(vegas.Project); g.Add(evVideo); g.Add(evAudio); vegas.Project.TrackEventGroups.Add(g);`).
- `Project.CommandMarkers` (`CommandMarkerList`):
  - `CommandMarker(position)`, `CommandMarker(position, commandType, parameter)` e `CommandMarker(position, commandType, parameter, comment)`.
  - Propriedades e métodos: `Position`, `CommandType`, `CommandParameter`, `Comment` (sincronizado com `Label`), `SetCommand(MarkerCommandType, string)`.
  - `MarkerCommandType`: tipos pré-definidos (`CEA608CC1`, `CEA608CC2`, `CEA608CC3`, `CEA608CC4`, `CEA708`, `Caption`, `WMClosedCaption`, `URL`, `Text`, `WMText`, `WMURL`, `WMScript`, `WMHeader`, `WMFileName`, `WMIndex`, `WMTextHeadline`, `WMTextLyric`, `Unknown`) e nomes personalizados via `new MarkerCommandType("MeuTipo")`.
  - Marcadores `CEA608CC1`..`CEA608CC4` e `CEA708` são exibidos diretamente na sobreposição de legendas da Prévia de Vídeo (`CC1`–`CC4`); um marcador no mesmo canal com `CommandParameter = ""` limpa a legenda ativa naquele instante.

---

## 6. Interface Gráfica Multiplataforma (`WinForms` vs. `WinFormsNeoveg`)

Para que o mesmo script funcione no **Windows, Linux e macOS** sem reescrever a interface:

- **No Windows** (com `Microsoft.WindowsDesktop.App` embutido ou instalado): o script usa o `System.Windows.Forms` nativo em uma thread STA.
- **No Linux, macOS e em ambientes sem `WindowsDesktop`:** o Neoveg compila automaticamente a camada própria `WinFormsNeoveg` (`crates/neoveg_scripting/src/winforms_shim.rs`), que serializa os formulários e diálogos para o editor desenhá-los nativamente em `egui` (`crates/neoveg_ui/src/script_forms.rs`) com suporte aos temas do Neoveg.
- **No modo CLI sem interface (`--run-script`):** `MessageBox` retorna o botão padrão; `Form.ShowDialog()` e diálogos de arquivo retornam `DialogResult.Cancel`.

### Controles e diálogos portáteis (Windows + Linux + macOS)

| Categoria | Tipos suportados nos dois modos |
|---|---|
| **Janelas e alertas** | `Form` (`ShowDialog`), `MessageBox` (`Show` com botões e ícones padrão), `Application` |
| **Entrada e texto** | `Label`, `TextBox` (simples, `Multiline`, `ReadOnly`, senha), `NumericUpDown` |
| **Seleção e ação** | `Button` (`DialogResult`, `AcceptButton`, `CancelButton`), `CheckBox`, `RadioButton`, `ComboBox`, `ListBox` |
| **Agrupamento** | `GroupBox`, `Panel` |
| **Diálogos de arquivo** | `OpenFileDialog`, `SaveFileDialog`, `FolderBrowserDialog` |

### Boas práticas para formulários multiplataforma

1. Use sempre **`Form.ShowDialog()`** em scripts — `Form.Show()` (não modal) não existe fora do Windows (para janelas persistentes, crie uma extensão com `DockableControl`).
2. Para listas que podem crescer (como trilhas, regiões ou modelos de render), prefira **`ListBox`** ou **`ComboBox`**: na camada `WinFormsNeoveg`, `Panel` funciona como contêiner de posicionamento, mas **não possui barra de rolagem própria**.
3. Evite desenho GDI+ personalizado (`OnPaint`, `Graphics`, `Bitmap`) e chamadas P/Invoke exclusivas do Win32.
4. Para recursos opcionais do Windows como `Clipboard`, acesse via reflexão ou capture exceções graciosamente para manter compatibilidade no Linux/macOS (veja [`extensions/capitulos-do-youtube/CapitulosDoYoutube.cs`](../extensions/capitulos-do-youtube/CapitulosDoYoutube.cs)).

---

## 7. Scripts e Extensões de Fábrica Incluídos

### Scripts de fábrica (`scripts/`)

| Arquivo | Função |
|---|---|
| [`AgruparEventosVideoEAudio.cs`](../scripts/AgruparEventosVideoEAudio.cs) | Agrupa eventos de vídeo e áudio que começam e terminam nos mesmos instantes |
| [`RenderizarEmLote.cs`](../scripts/RenderizarEmLote.cs) | Formulário multiplataforma para renderizar o projeto inteiro, seleção ou cada região em múltiplos formatos de uma vez |
| [`RenderizarTrilhasDeAudio.cs`](../scripts/RenderizarTrilhasDeAudio.cs) | Exporta cada trilha de áudio como um arquivo separado (*stems*), restaurando o estado de Mute/Solo ao final |
| [`EstereoParaMono.cs`](../scripts/EstereoParaMono.cs) | Separa eventos de áudio estéreo em duas trilhas mono pareadas (`LeftOnly` / `RightOnly`) e agrupadas |
| [`RemoverLetterbox.cs`](../scripts/RemoverLetterbox.cs) | Ajusta o Pan/Crop de eventos com proporção diferente da saída (letterbox/pillarbox) para preencher o quadro de forma idempotente |
| [`AdicionarTimecode.cs`](../scripts/AdicionarTimecode.cs) | Aplica o efeito `Timecode` em todas as mídias de vídeo do `MediaPool` (idempotente) |
| [`RemoverTimecode.cs`](../scripts/RemoverTimecode.cs) | Remove o efeito `Timecode` de todas as mídias do `MediaPool` |
| [`ImportarLegendasFechadas.cs`](../scripts/ImportarLegendasFechadas.cs) | Importa arquivos `.srt` e `.vtt` como marcadores `CommandMarker` (`CEA608CC1`) com marcadores de limpeza |
| [`ExportarLegendasFechadas.cs`](../scripts/ExportarLegendasFechadas.cs) | Exporta marcadores de legenda de `Project.CommandMarkers` para `.srt` ou `.vtt` |

### Extensões de fábrica (`extensions/`)

| Pasta | Comando / Categoria | Função |
|---|---|---|
| [`extensions/capitulos-do-youtube/`](../extensions/capitulos-do-youtube/) | *Capítulos do YouTube* (`Tools`) | Gera lista de capítulos (`0:00 ...`) a partir dos marcadores, grava `.txt` e copia no Windows |
| [`extensions/lista-de-midia-para-entrega/`](../extensions/lista-de-midia-para-entrega/) | *Lista de mídia para entrega* (`Tools`) | Exporta `.csv` (UTF-8 com BOM) listando mídias usadas, contagem de usos, primeiro uso e status offline |
| [`extensions/resumo-do-projeto/`](../extensions/resumo-do-projeto/) | *Resumo do projeto* (`View`) | Abre painel `DockableControl` atualizado em tempo real pelos eventos do projeto |

---

## 8. Diferenças em Relação ao VEGAS Pro e Limites de Segurança

- **Aplicação atômica por execução:** no VEGAS Pro cada chamada altera o projeto em tempo real; no Neoveg as alterações do script são validadas e aplicadas atomicamente ao final em um único passo de Desfazer. `Vegas.Render` aplica o estado atual de `Mute`/`Solo` das trilhas existentes antes de renderizar, mas demais edições feitas no mesmo script só entram no projeto ao término do script.
- **Seleção de trilha:** o Neoveg mantém uma trilha selecionada por vez. Se o script marcar `Selected = true` em várias trilhas, a primeira fica selecionada e o Neoveg exibe um aviso.
- **Propriedades somente leitura:** `Project.Video` e `Project.Audio` são somente leitura via script (alteram-se em *Propriedades do projeto*). `Vegas.Generators` ainda é vazio.
- **Eventos de extensão não gerados:** `CreateJumpList`, `MissingMedia`, `AppSkinChanged`, `UploadStarted`/`Progress`/`Finished`, `MediaSelectionChanged` e `ColorGradingLevelChanged` existem na assinatura para compatibilidade de carga, mas não são disparados.
- **Limites de segurança (§0.4 — proteção contra entradas hostis):**
  - Máximo de **4.096** operações/itens adicionados por execução (`tracks`, `events`, `markers`, `command_markers`, `regions`, `media_effects`, `commands`, `messages`).
  - Máximo de **64** mídias importadas via `AddMedia`/`new Media(path)` por execução.
  - Máximo de **64** efeitos por trilha, evento ou mídia, e **4.096** quadros-chave por parâmetro tipado.
  - Máximo de **100.000** pontos por envelope e **26** barramentos auxiliares de áudio.
  - Máximo de **256** controles por formulário `WinFormsNeoveg` e **256** arquivos `.dll` de extensão.
- **Sala limpa (Clean Room):** nunca copie código, presets, strings ou ícones do VEGAS Pro ou de outros softwares proprietários em scripts ou extensões destinados ao Neoveg ou à Loja.

---

## 9. Publicando na Loja de Scripts (`LARPFX-ori/neoveg-marketplace`)

A aba **Loja de scripts** do Neoveg consome o catálogo `index.json` (formato `1`) do repositório público [`LARPFX-ori/neoveg-marketplace`](https://github.com/LARPFX-ori/neoveg-marketplace). Ao instalar um pacote, o Neoveg baixa cada arquivo listado, confere tamanho e **SHA-256** e move a pasta atomicamente para `loja/<id>/`.

### Estrutura de um pacote

Os pacotes ficam em `pacotes/<id>/` no repositório `neoveg-marketplace`. O `id` deve usar apenas letras minúsculas, dígitos e hífens simples (`[a-z0-9-]`, até 64 caracteres, sem começar/terminar com `-` nem conter `--`).

Tipos (`tipo`) aceitos no `index.json`:

- `"script-cs"` — script C#; `entrada` aponta para o arquivo `.cs` principal.
- `"script-py"` — script Python auxiliar; `entrada` aponta para o `.py`.
- `"extensao"` — extensão em código-fonte; `entrada` aponta para `extensao.json` (`{"formato": 1, "fontes": [...]}`).

Exemplo de entrada em `index.json`:

```json
{
  "id": "meu-script-exemplo",
  "nome": "Meu Script de Exemplo",
  "descricao": "Resumo objetivo do que o script faz.",
  "versao": "1.0.0",
  "tipo": "script-cs",
  "autor": "Seu Nome",
  "licenca": "MIT OR Apache-2.0",
  "fonte": "https://github.com/seu-usuario/meu-script-exemplo",
  "neoveg_min": "0.5.0",
  "entrada": "MeuScript.cs",
  "tags": ["timeline", "marcadores"],
  "arquivos": [
    {
      "caminho": "MeuScript.cs",
      "tamanho": 1234,
      "sha256": "<hash-sha256-em-minusculas>"
    }
  ]
}
```

### Regras validadas automaticamente pelo Neoveg

- **Licenças SPDX permitidas:** `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `MPL-2.0`, `OFL-1.1`, `Ubuntu-font-1.0`, `Bitstream-Vera`, `CC0-1.0`, `CC-BY-4.0`, `CC-BY-SA-4.0`, `LicenseRef-Public-Domain` (expressões combinadas com `OR` / `AND` são aceitas desde que todos os termos estejam na lista).
- **Extensões de arquivo permitidas:** `.cs`, `.py`, `.md`, `.txt`, `.json`, `.config`, `.xml`, `.png`, `.svg` (binários `.dll`/`.exe` são recusados pela Loja).
- **Limites do pacote:** até **64** arquivos, **1 MiB** por arquivo e **5 MiB** no total do pacote.
- **Caminhos seguros:** relativos com `/`, sem `.` nem `..`, usando apenas `[A-Za-z0-9._-]`.

### Checklist antes de abrir o PR no `neoveg-marketplace`

1. Teste o script/extensão localmente na pasta `scripts/` ou `extensions/` do Neoveg.
2. Verifique que a execução é idempotente quando aplicável, usa `UndoBlock` e não falha com projeto vazio ou sem seleção.
3. Se usar formulários WinForms, confira que utiliza apenas controles portáteis (seção 6) e funciona no Linux/macOS sem depender de APIs exclusivas do Windows.
4. Confirme que não há arquivos proprietários nem código copiado de terceiros sem licença compatível, e calcule tamanho + SHA-256 exatos de cada arquivo no `index.json`.
