# ADR 0004 — Servidor + clientes, y modos self-hosted / cloud

- **Estado**: aceptada
- **Fecha**: 2026-12-05
- **Contexto**: el producto debe funcionar instalado por el usuario y también
  como servicio con planes de pago; los chequeos no pueden depender del
  teléfono.

## Contexto

Un vigilante debe estar encendido 24/7. Ni un teléfono ni una app de escritorio
apagada pueden garantizarlo: iOS/Android suspenden las apps en segundo plano y
CPUI 0.1.x no tiene tray/autostart. Por otro lado, se quiere monetizar con una
instancia gestionada (plan gratuito limitado y planes superiores).

## Decisión

**Un solo servidor headless + apps cliente**, con dos modos elegidos en la app:

1. **Todo en uno (self-hosted)**: el usuario corre `monitex-server` en su
   equipo o VPS; la app se conecta a esa URL. Sin cuenta, sin cuotas de
   negocio.
2. **Monitex Cloud**: la app se conecta a la instancia gestionada; el servidor
   aplica planes y cuotas (`accounts.plan_code`), ver
   [modos-y-planes.md](../architecture/modos-y-planes.md).

Consecuencias de diseño:

- **Multi-tenant desde el día 1**: toda fila de negocio lleva `account_id`
  aunque self-hosted tenga una sola cuenta. Evita una migración futura.
- La app de escritorio puede arrancar el servidor **embebido** en
  `127.0.0.1` (feature `embedded-server`) para probar sin VPS; es el mismo
  binario y la misma API.
- La UI es idéntica en ambos modos; solo cambia la URL base y el token.

## Consecuencias

- El producto sigue siendo útil aunque la UI móvil tarde (API + panel desktop).
- El modo cloud requiere autenticación real, cuotas y (F8) facturación.
- Los planes son datos (`plans`), no código: se ajustan sin recompilar.
- Nunca se borran datos al bajar de plan: se pausan monitores sobrantes.

## Alternativas descartadas

- **Solo app de escritorio con motor embebido**: no vigila si el equipo se
  apaga; no es un UptimeRobot.
- **Solo cloud**: contradice el requisito self-hosted y de privacidad.
- **Dos productos separados (web + app)**: duplica mantenimiento y rompe la
  promesa de "misma app en todas partes".
