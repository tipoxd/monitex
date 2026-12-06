# Motor de chequeos e incidentes

Este documento explica cómo el servidor decide que algo "está caído" y cuándo
avisar. Es la parte más delicada del producto: un falso positivo despierta a
la gente a las 3 a.m.

## 1. Scheduler

Un único scheduler por proceso (no una tarea por monitor: con 500 monitores
eso serían 500 sleeps y el orden de ejecución sería inmanejable).

- Heap binario de `(next_run_at, monitor_id)`.
- Delay inicial aleatorio ("jitter") de hasta un 10 % del intervalo para no
  golpear todos los endpoints en el mismo segundo.
- Semáforo de concurrencia (`max_in_flight`, por defecto 32).
- `tokio::select!` entre `sleep_until(next)` y la señal de apagado; el apagado
  drena lo que está en vuelo y persiste el estado.
- Si el proceso estuvo parado, al arrancar los monitores vencidos se ejecutan
  escalonados, no todos a la vez.

```rust
loop {
    let Some(next) = heap.peek() else { break };
    tokio::select! {
        _ = sleep_until(next.due) => {
            let permit = semaphore.clone().acquire_owned().await?;
            let probe = probes.get(next.monitor.kind);
            tokio::spawn(async move { let _permit = permit; run_probe(probe).await });
            heap.update_next(next.monitor, clock.now() + next.monitor.interval);
        }
        _ = shutdown.cancelled() => break,
    }
}
```

## 2. Probes

| Kind | Qué hace | Clasificación |
|---|---|---|
| `http` | Petición HTTP(S) con método, headers, timeout, redirects limitados | `Ok`, `BadStatus`, `BodyMismatch`, `Timeout`, `DnsError`, `TlsError`, `ConnectError` |
| `tcp` | `TcpStream::connect` a host:puerto | `Ok`, `Timeout`, `DnsError`, `ConnectError` |
| `heartbeat` | Endpoint pasivo: el monitor "late" cuando un cron llama a `POST /api/v1/heartbeat/:token` | `Ok` si late dentro del periodo, `Timeout` si no |

Reglas HTTP:

- `User-Agent: monitex/<version> (+<repo>)` para que sea identificable.
- No seguir más de 3 redirects; un 3xx con `expected_status` 3xx es válido.
- Timeout total por chequeo (conexión + headers + body) = `timeout_ms`.
- Keyword: si está definida, se busca en los primeros 256 KiB del body.
- Nunca se guarda el body completo (privacidad y tamaño): solo `error_kind`,
  status y latencia.
- Certificado TLS: `tls_days` = días hasta expirar (aviso cuando < 14).

La latencia se mide con `Instant` desde el inicio del intento hasta el primer
byte de respuesta (TTFB), que es lo que percibe el usuario.

## 3. Máquina de estados de un incidente

Estados por monitor: `UP`, `DOWN`, `DEGRADED` (fallos parciales, F8).

```
        retries_down fallos consecutivos
 UP ───────────────────────────────────────► DOWN
  ▲                                            │
  │        retries_up éxitos consecutivos       │ se abre incidente
  └────────────────────────────────────────────┘ y se notifica

 DOWN --(recordatorio cada reminder_min)--► notificación de recordatorio
 DOWN --(ack del usuario)-----------------► silencio hasta resolución
```

Reglas:

- `retries_down` (defecto 3) y `retries_up` (defecto 2) son por monitor.
- Un incidente abierto se reutiliza: nunca se duplican avisos del mismo corte.
- Al resolver se calcula la duración y se informa; el incidente queda en
  historial.
- Si el monitor se pausa (`enabled=false`) mientras está caído, el incidente
  se resuelve con causa `paused`.
- Cambiar `retries_*` o el intervalo no altera incidentes en curso.

## 4. Inyección de reloj y azar

`monitex-core` recibe un trait `Clock` (y `Rng` solo donde haga falta). En
producción es `SystemClock`; en tests, `FakeClock` que avanza manualmente.

```rust
pub trait Clock { fn now(&self) -> Timestamp; }

#[test]
fn tres_fallos_seguidos_abren_incidente() {
    let mut engine = Engine::with(fake_clock(), monitor_con(retries_down = 3));
    for _ in 0..2 { engine.record(CheckOutcome::failure(Timeout)); }
    assert!(engine.incident().is_none());
    engine.record(CheckOutcome::failure(Timeout));
    assert_eq!(engine.incident().unwrap().cause, Cause::Timeout);
}
```

## 5. Escrituras y consistencia

- `check_results` se inserta en batch (por segundo) para no hacer un fsync por
  chequeo; WAL + `synchronous=NORMAL` en self-hosted.
- El incidente y su evento de notificación se escriben en la **misma
  transacción**; el outbox se procesa fuera (patrón *transactional outbox*).
- Si el proceso cae, al reiniciar se recuperan `pending` del outbox y los
  incidentes abiertos (no se pierde estado).

## 6. Pruebas

- Unitarias (core): clasificación, transiciones, cálculo de uptime.
- Integración (engine): probe falso + SQLite temporal + `FakeClock`.
- Humo: un `monitex-server check --once` real contra `httpbin`/local.
- Nunca tests dependientes de Internet en CI: se usa un servidor HTTP local.

## 7. Rendimiento objetivo (self-hosted modesto, 2 vCPU)

- 100 monitores cada 60 s: < 2 % CPU, ~30 MB RAM.
- 500 monitores cada 60 s con concurrencia 32: < 15 % CPU.
- Insertar 8 chequeos/s en SQLite WAL: sin contención apreciable.
