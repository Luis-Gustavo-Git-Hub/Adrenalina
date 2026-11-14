# Ajuste de saturação por software

## GNOME Shell e perfis por jogo

Se Mutter não anunciar `supports-color-transform`, o Adrenalina pode instalar a
extensão própria `EmberGPU Saturation` para GNOME Shell. A instalação é por
usuário, dentro de `~/.local/share/gnome-shell/extensions/`. O app preserva as
outras extensões habilitadas e registra esta para a próxima sessão. Como o
GNOME Shell não reconhece uma extensão nova na sessão já aberta, é necessário
sair da sessão GNOME e entrar novamente; o app informa esse estado. A remoção
retira a extensão da lista habilitada e apaga apenas a pasta dela. No Flatpak,
a operação usa `flatpak-spawn --host`; não exige root nem permissão de escrita
ampla no host.

A extensão aplica saturação como efeito de shader à camada `uiGroup` do GNOME,
que é renderizada sobre as janelas. Ela desativa o direct scanout enquanto está
ativa para que o compositor não ignore o efeito. Observa a janela em foco e lê
`~/.config/embergpu/saturation-profiles.json`. Os perfis por
jogo são indexados pelo AppID Steam, lido do ambiente do PID da janela
(`SteamAppId`, `SteamGameId` ou `STEAM_COMPAT_APP_ID`). Se o processo não expõe
um desses valores, aplica-se o valor global. A extensão precisa ficar ativa
durante o jogo para acompanhar a janela. O efeito também pode aparecer em
capturas do GNOME; HDR e janelas que contornam a composição não têm garantia.

## Estado da implementação

- **GNOME/Mutter:** o app detecta a sessão e consulta `supports-color-transform` para cada saída antes de habilitar os controles. Se o compositor ou driver não anunciar suporte, a interface explica a indisponibilidade e não grava a alteração como aplicada.
- **KDE Plasma/KWin 6:** o app oferece instalar um efeito de usuário do KWin e controlar a saturação global com a API de efeitos do compositor. A instalação é feita com `kpackagetool6`; a configuração fica limitada às chaves próprias do efeito em `kwinrc`, que são apagadas ao remover a integração. Ainda é necessário validar a instalação em uma sessão Plasma real antes de considerar o suporte confirmado.
- **Outros compositores:** os controles ficam indisponíveis em vez de presumir suporte.

## Limitações

O ajuste de Mutter usa uma matriz de transformação de cor por monitor. Ele não é um controle de shader dentro do jogo. Um jogo em tela cheia pode usar direct scanout e ignorar efeitos do compositor; HDR, captura de tela e monitores espelhados também exigem validação própria.

## Limitações e validação pendente

O backend KDE depende do KWin 6 e das ferramentas do host (`kpackagetool6`, `kwriteconfig6` e `qdbus6` ou alternativa Qt 6). Não instala código no sistema como root: o pacote do efeito fica no diretório de dados do usuário. Se a instalação/configuração falhar, o app tenta remover o efeito instalado e informa o erro. Testar em uma sessão Plasma real continua necessário, incluindo desinstalação, reinício da sessão, HDR, múltiplos monitores e jogos em tela cheia.
