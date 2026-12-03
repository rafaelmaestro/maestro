# Spec Delta

## Purpose

A auditoria de código do Maestro: o que o Claude procura em cada pilar marcado, que evidência um achado precisa ter e como a segunda passada descarta falsos positivos.

## ADDED Requirements

### Requirement: Checklist de otimização no pilar Custos & Performance
Com o pilar Custos & Performance marcado, as instruções da análise SHALL listar o que procurar: chamada HTTP/gRPC/SDK repetida no mesmo fluxo, cliente ou conexão criado a cada chamada, evento ou mensagem consumido ou processado mais de uma vez, chamada ou query dentro de loop (N+1), chamadas independentes em série, leitura ou cálculo pesado repetido sem cache e polling onde caberia evento.

#### Scenario: Pilar marcado
- **WHEN** o usuário roda a auditoria com Custos & Performance marcado
- **THEN** as instruções da análise trazem o checklist com chamadas HTTP repetidas, consumo de eventos repetido, N+1, chamadas em série, cache ausente e polling

#### Scenario: Pilar desmarcado
- **WHEN** o usuário roda a auditoria sem Custos & Performance
- **THEN** as instruções da análise não trazem o checklist de otimização

### Requirement: Evidência de repetição cita todos os pontos
Um achado de chamada ou consumo repetido SHALL citar, com `arquivo:linha`, cada ponto que repete a chamada ou o consumo, e o impacto SHALL estimar o desperdício (chamadas por request ou processamentos por evento). Um achado assim com um ponto só SHALL entrar com confiança baixa.

#### Scenario: Mesma chamada em dois pontos do fluxo
- **WHEN** um handler e o serviço que ele chama buscam o mesmo recurso HTTP no mesmo request
- **THEN** o achado traz os dois `arquivo:linha` na evidência, sugere buscar uma vez e reaproveitar, e o impacto diz "2 chamadas por request onde basta 1"

#### Scenario: Evento consumido duas vezes
- **WHEN** dois subscribers do mesmo tópico fazem o mesmo trabalho com a mesma mensagem
- **THEN** o achado cita os dois subscribers e a assinatura do tópico, e o impacto diz quantos processamentos sobram por mensagem

### Requirement: Verificação descarta repetição intencional
A verificação adversarial SHALL descartar achado de repetição quando o código mostra que ela é intencional ou já mitigada: retry ou releitura para consistência, cache ou deduplicação em outra camada, idempotência no consumidor, ou consumidores com propósitos diferentes.

#### Scenario: Cache já existe
- **WHEN** um achado aponta chamada HTTP repetida e o cliente usado já tem cache por request
- **THEN** a verificação marca o achado como não sustentado e cita o cache no motivo

#### Scenario: Consumidores com propósitos diferentes
- **WHEN** um achado aponta dois consumidores do mesmo evento e um grava no banco enquanto o outro só envia notificação
- **THEN** a verificação descarta o achado
