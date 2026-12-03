# Tasks

## 1. Prompt da análise

- [x] 1.1 Em `audit::prompt` (`src/audit.rs`), quando `o.pillars` contém `custo`, acrescentar ao prompt um bloco "Custos & Performance, procure:" com o checklist da proposta (HTTP/gRPC/SDK repetido no fluxo, cliente/conexão por chamada, evento consumido ou processado mais de uma vez, N+1, chamadas independentes em série, cálculo/leitura repetido sem cache, polling). Sem o pilar, o bloco não entra. Verifica: teste da 3.1.
- [x] 1.2 No mesmo bloco, a regra de evidência: achado de repetição cita cada ponto com `arquivo:linha`, o `impact` estima chamadas por request ou processamentos por evento, e com um ponto só vai com `confidence` baixa. Verifica: teste da 3.1.

## 2. Verificação adversarial

- [x] 2.1 Em `audit::verify_prompt`, acrescentar à lista de falsos positivos: repetição intencional (retry, releitura para consistência), cache ou dedup em outra camada, consumidor idempotente e consumidores com propósitos diferentes. Entra sempre, sem depender do pilar, porque `verify_prompt` não recebe os pilares e a frase só pesa quando há achado desse tipo. Verifica: teste da 3.2.

## 3. Testes e docs

- [x] 3.1 Teste no `mod tests` de `src/audit.rs`: `prompt` com `custo` contém "chamada HTTP" e "evento"; sem `custo`, não contém. `cargo test audit` passa.
- [x] 3.2 Teste: `verify_prompt` contém "cache" e "idempotente". `cargo test audit` passa.
- [x] 3.3 Atualizar o prompt documentado em `docs/DESIGN.md` §11 com o bloco do pilar `custo` e a linha nova da verificação. Verifica: o trecho no doc bate com o texto do código.
- [x] 3.4 `cargo clippy --all-targets` e `cargo test` limpos.
