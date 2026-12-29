# Arquitetura — Nexy App de PC

Baseado em `INSTRUCOES.md`.

## 1. Visão geral

Um assistente com "olhos e mãos" que:
- recebe pedidos por escrito (caixa de texto) ou por voz (dizer "Nexy");
- vê o ecrã e age no PC;
- mostra a mão a mexer enquanto trabalha.

## 2. Componentes

| Componente | Função | Decisão |
|---|---|---|
| Atalho de teclado | Abre uma caixa de texto | `ctrl + space` |
| Caixa de texto | Entrada de pedido escrito | GUI: egui (leve, bonita, sem roxo) |
| Deteção de voz "Nexy" | Abre ondas do microfone + botão de enviar | Voz: escolha do dev (ver secção 5) |
| Captura de ecrã | Vê o ecrã (só quando pedem algo) | Windows API direta |
| Ações no PC | Teclado, rato, abrir ficheiros, etc. | Automação: escolha do dev (ver secção 5) |
| IA / cérebro e olhos | API NVIDIA `nemotron-3.5-super-vl-120b` | Definido (ver secção 4) |
| IA / decisão de segurança | Opcional `nemotron-3.5-decision-8b` | Definido (ver secção 4) |
| Tecla de emergência | Pára tudo | `ctrl + alt + space` |
| Confirmações | Antes de apagar/enviar/instalar | Fluxo de UI (ver secção 5) |
| Mão visível | Animação/indicação de ação em curso | Mão em tempo real a mexer (tipo a ir para botão) |

## 3. Fluxo de interação

1. Utilizador pressiona `ctrl + space` **OU** diz "Nexy".
2. Abre-se caixa de texto **ou** ondas do microfone com botão de enviar.
3. O pedido vai para a API da NVIDIA (cérebro e olhos).
4. Se o pedido envolver ação no PC, decidir se é segura (opcional: modelo de decisão).
5. Pede confirmação se for apagar, enviar ou instalar.
6. Executa a ação no PC e mostra a mão a mexer em tempo real.
7. `ctrl + alt + space` pára tudo a qualquer momento.

## 4. IA (API NVIDIA)

Endpoint: `https://integrate.api.nvidia.com/v1/chat/completions`

- Modelo principal: `nvidia/nemotron-3.5-super-vl-120b-a12b` (cérebro e olhos, early access)
- Alternativa: `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
- Decisão de segurança (opcional): `nvidia/nemotron-3.5-decision-8b` em `/v1/systemone` — só decide, não conversa nem vê imagens.

**Regras:**
- A chave da API nunca vai para o repositório (usa `.env` ou variável de ambiente).
- A IA não corre comandos livres no PC.
- Só vê o ecrã quando o utilizador pede algo.

## 5. Escolhas de bibliotecas (a confirmar/implementar)

### GUI — egui (Recomendado)
Motivo: leve, imediato, fácil de controlar as cores (evitar roxo), boa para sobreposição no ecrã e caixa de texto.

Alternativas: `iced`, `slint`.

### Voz — deteção de "Nexy" + ondas do microfone (escolha do dev)
Sugestão:
- `cpal` — captura de áudio do microfone em tempo real (ondas).
- `vosk` ou `snowboy` — deteção de palavra-chave offline "Nexy".
- Ou enviar áudio para a API NVIDIA para processar.

### Automação do PC — teclado e rato (escolha do dev)
Sugestão:
- `inputbot` — simulação simples de teclado e rato.
- `windows` crate — API direta do Windows (já usado para captura de ecrã).

### Confirmações
Diálogo de confirmação na GUI (egui) antes de qualquer ação de apagar, enviar ou instalar.

### Mão visível
Sobreposição (overlay) na GUI com animação de mão a mover-se em direção ao alvo (botão, campo de texto, etc.) enquanto a ação está a correr.

## 6. Segurança

- Tecla de emergência `ctrl + alt + space` pára tudo.
- Confirmação antes de apagar, enviar ou instalar.
- Ecrã só visível quando pedem algo.
- IA não corre comandos livres.
- Chave da API fora do repositório (`.env` já no `.gitignore`).

## 7. Licença

GPL-3.0-or-later. Ver ficheiro `LICENSE`.

**Autor:** gamDev

## 8. Repositório GitHub

Utilizador: `gamDev`  
Repositório: `nexy-desktop` (a definir)

> ⚠️ Git não está instalado nesta máquina. Para inicializar o repositório, instale o Git e corra:
> ```sh
> cd D:\Projetos\NexyDive\nexy-desktop
> git init
> git add -A
> git commit -m "Inicializa projeto Nexy app de PC (Rust)"
> ```
