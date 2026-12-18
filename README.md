# Comandera

Sistema web de comandas para restaurantes: salón, cocina, inventario con recetas, caja y compras. Backend en **Rust** (Axum + SQLx) con renderizado en el servidor (Askama) y HTMX. Base de datos **PostgreSQL** (compatible con Supabase).

## Módulos

| Módulo | Qué resuelve |
| --- | --- |
| **Ventas / comandas** | Tablero de mesas, toma de pedido, modificación con trazabilidad, precuenta e impresión. |
| **Cocina** | Tickets sin datos del cliente; platos pendientes, ya salidos, cambios de la última modificación. |
| **Inventario** | Productos simples, preparados (con receta) e ingredientes; stock, mínimos, movimientos y ajustes. |
| **Caja y pagos** | Apertura/cierre de turno, cobros por método, historial y diferencia de caja. |
| **Compras** | Requisiciones de cocina, aprobación/ rechazo por supervisor, registro de compras que suben stock y proveedores. |
| **Sistema** | Usuarios con roles, ajustes del local (nombre, color de acento y logo), modo claro/oscuro y auditoría de acciones. |

## Roles

- **Administrador**: acceso total y administración de usuarios.
- **Supervisor** y **Cocinero**: roles descriptivos; sus módulos y acciones se asignan por usuario desde **Usuarios → Editar → Permisos de acceso**.

Los checks también se aplican en las rutas del servidor, no solo en el menú. Por ejemplo, al marcar únicamente **Crear requisiciones**, el usuario podrá enviar y consultar sus propias solicitudes, sin acceso a cocina, proveedores, compras recibidas ni otros módulos. Los usuarios existentes conservan permisos equivalentes a su rol anterior; las cuentas nuevas empiezan sin permisos hasta que el administrador los seleccione. Cambiar los permisos afecta también a las sesiones abiertas.

Reglas clave:

- Confirmar una comanda ocupa la mesa; al entregar queda **en espera**; solo el pago la libera.
- Una comanda confirmada no se edita en silencio: cada modificación sube la versión, deja la etiqueta `MODIFICADA` y cocina ve **+ agregado / − quitado**.
- Los productos **preparados** se venden desde el inventario de unidades terminadas. Registrar producción descuenta los ingredientes de la receta y aumenta el stock terminado.
- Los platos ya preparados no se vuelven a preparar al modificar la comanda.

## Requisitos

- Rust estable (probado con 1.100).
- PostgreSQL 14+ (o un proyecto Supabase).
- Opcional para recompilar estilos: Tailwind CSS v4 standalone.

## Puesta en marcha local

1. Copia variables de entorno:

   ```bash
   cp .env.example .env
   ```

2. Ajusta `DATABASE_URL` y establece una contraseña de administrador única de al menos 12 caracteres. Para un Postgres local:

   ```env
   DATABASE_URL=<cadena-de-conexion-local-de-PostgreSQL>
   ADMIN_PASSWORD=<frase-larga-unica-de-al-menos-12-caracteres>
   SEED_DEMO=true
   DEMO_PASSWORD=<otra-frase-unica-de-al-menos-12-caracteres>
   ```

   No guardes las credenciales reales en `.env.example` ni en el repositorio. `.env` está excluido por Git; en producción usa el gestor de secretos del proveedor.

3. Ejecuta (aplica migraciones y crea el admin inicial automáticamente):

   ```bash
   cargo run
   ```

   Abre <http://127.0.0.1:8080>. Con `SEED_DEMO=true` se cargan 10 mesas, catálogo con recetas y usuarios demo:

   | Rol | Correo | Contraseña |
   | --- | --- | --- |
   | Admin | `ADMIN_EMAIL` (por defecto `admin@comandera.local`) | `ADMIN_PASSWORD` |
   | Supervisor | `supervisor@comandera.local` | `DEMO_PASSWORD` |
   | Cocinero | `cocinero@comandera.local` | `DEMO_PASSWORD` |

   `DEMO_PASSWORD` solo es necesaria si `SEED_DEMO=true`. No habilites datos demo en producción.

4. Recompilar CSS tras cambiar plantillas o clases:

   ```bash
   tailwindcss -i static/css/input.css -o static/css/app.css --minify
   ```

   El binario `tailwindcss` v4 standalone se descarga desde las releases de Tailwind Labs. El CSS compilado se versiona para que el despliegue no dependa de Node.

## Variables de entorno

| Variable | Default | Descripción |
| --- | --- | --- |
| `DATABASE_URL` | — (obligatoria) | Cadena de conexión PostgreSQL/Supabase. |
| `DATABASE_MAX_CONNECTIONS` | `10` | Tamaño del pool. |
| `BIND_ADDR` | `0.0.0.0:8080` | Dirección de escucha. |
| `APP_ENV` | `development` | `production` activa cookies seguras por defecto. |
| `COOKIE_SECURE` | según `APP_ENV` | Fuerza cookies `Secure` (requiere HTTPS). |
| `SESSION_HOURS` | `12` | Duración de la sesión. |
| `DB_TIMEZONE` | `America/Caracas` | Zona horaria de la conexión. |
| `ADMIN_EMAIL` / `ADMIN_PASSWORD` / `ADMIN_NAME` | ver `.env.example` | Datos del administrador inicial; `ADMIN_PASSWORD` es obligatoria y debe tener al menos 12 caracteres. |
| `SEED_DEMO` / `DEMO_PASSWORD` | `false` / obligatoria si `SEED_DEMO=true` | Datos de demostración; contraseña de al menos 12 caracteres. |
| `RESTAURANT_NAME` / `CURRENCY_SYMBOL` | `Comandera` / `$` | Valores iniciales; luego se editan en **Ajustes**. |

## Supabase

1. Crea el proyecto y copia la cadena **pooler / transaction** (puerto `6543`) con `?sslmode=require`.
2. Define `DATABASE_URL` con usuario, contraseña y host del pooler.
3. La app ejecuta `migrations/` al arrancar (`sqlx::migrate!`). El schema incluye tablas, secuencias, índices y triggers de `updated_at`.
4. No necesitas el SDK de Supabase: el acceso es SQL directo sobre Postgres.

## Despliegue

La app es un servidor Rust con renderizado SSR, así que necesita un host que ejecute procesos.

Opciones listas en el repo:

- **Fly.io**: `fly launch --no-deploy` (usa `fly.toml` + `Dockerfile`) y `fly secrets set DATABASE_URL=... ADMIN_PASSWORD=...`.
- **Railway**: conecta el repo (usa `railway.json` + `Dockerfile`) y define las variables.
- Cualquier host con Docker: `docker build -t comandera . && docker run -p 8080:8080 --env-file .env comandera`.

Checklist de producción:

- `APP_ENV=production`, `COOKIE_SECURE=true` y HTTPS.
- `DATABASE_URL` al pooler de Supabase con `sslmode=require`.
- Credenciales de admin fuertes; `SEED_DEMO=false`.
- Healthcheck: `GET /healthz`.

## Estructura

```
migrations/           Schema SQL (fuente de verdad)
src/
  auth.rs             Sesiones, cookies, CSRF, hashing Argon2
  roles.rs            Matriz de permisos por rol
  routes/             Handlers por módulo (pos, kitchen, catalog, payments, purchasing, users…)
  services/           Reglas de negocio (orders, stock, cash)
  web.rs              Layout, navegación, flash y render Askama
templates/            Vistas Askama (SSR)
static/               CSS compilado, HTMX y JS del POS
```

## Seguridad

- Contraseñas con Argon2; sesiones opacas en base de datos con cookie `HttpOnly`, `SameSite=Lax` y `Secure` en producción.
- CSRF en todos los formularios mutadores.
- Autorización por rol en cada handler y auditoría de acciones sensibles.
- Consultas parametrizadas (SQLx) en todo el código.
- Las contraseñas de inicialización no tienen valores predeterminados y nunca se escriben en los logs.
- Antes de publicar, revisa los archivos que vas a subir y el historial de Git por si alguna credencial estuvo expuesta anteriormente. Si se filtró, revócala y rótala; borrarla del último commit no la elimina del historial.
- Al crear el repositorio en GitHub, habilita secret scanning y push protection si están disponibles para el repositorio.
