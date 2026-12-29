# Nexy — App de PC (Rust)

Assistente com "olhos e mãos" que conversa e age no PC, por escrito ou por voz.

## Regras do projeto (INSTRUCOES.md)

- Não inventar funcionalidades. O que não estiver nas instruções, pergunta antes de fazer.
- Primeira app a fazer: app de PC em Rust.
- Segunda app (depois): app de telemóvel em Rust, com olhos e boca.
- IA: API da NVIDIA (`https://integrate.api.nvidia.com/v1/chat/completions`).
  - Cérebro e olhos: `nvidia/nemotron-3.5-super-vl-120b-a12b-a12b` (early access).
  - Alternativa: `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`.
  - Opcional, decisão de segurança: `nvidia/nemotron-3.5-decision-8b` (`/v1/systemone`).
- Segurança:
  - Tecla de emergência pára tudo.
  - Pede confirmação antes de apagar, enviar ou instalar.
  - Só vê o ecrã quando lhe pedem algo.
  - A IA não corre comandos livres.
  - A chave da API nunca vai para o repositório.
- Repositório: GitHub, licença GPL-3.0 ou posterior.

## Como começar

```sh
cd nexy-desktop
cargo build
cargo run
```

> ⚠️ A chave da API da NVIDIA nunca deve ser commitada. Crie um ficheiro `.env` (já no `.gitignore`) com:
> ```
> NEXY_API_KEY=sua_chave_aqui
> ```

## Decisões de arquitetura (ver ARQUITETURA.md)

- Atalho para abrir caixa de texto: `ctrl + space`
- Tecla de emergência: `ctrl + alt + space`
- GUI: egui (leve, bonita, sem roxo)
- Voz: deteção de "Nexy" + ondas do microfone (cpal)
- Captura de ecrã: Windows API direta (windows crate)
- Automação do PC: inputbot
- Mão visível: animação em tempo real no ecrã

## Licença

GPL-3.0-or-later. Consulte o ficheiro `LICENSE`.

**Autor:** gamDev  
**Repositório:** https://github.com/gamDev/nexy-desktop
