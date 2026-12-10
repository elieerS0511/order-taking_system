-- Comandera · esquema inicial
-- Pensado para PostgreSQL 15+ / Supabase.

create extension if not exists pgcrypto;

-- ---------------------------------------------------------------------------
-- Usuarios y sesiones
-- ---------------------------------------------------------------------------
create table users (
    id            uuid primary key default gen_random_uuid(),
    full_name     text not null,
    email         text not null unique,
    password_hash text not null,
    role          text not null check (role in ('admin', 'supervisor', 'cook')),
    active        boolean not null default true,
    created_at    timestamptz not null default now(),
    updated_at    timestamptz not null default now()
);

create table sessions (
    id         uuid primary key default gen_random_uuid(),
    token_hash text not null unique,
    csrf_token text not null,
    user_id    uuid not null references users(id) on delete cascade,
    created_at timestamptz not null default now(),
    expires_at timestamptz not null,
    ip         text,
    user_agent text
);

create index sessions_user_idx on sessions (user_id);
create index sessions_expires_idx on sessions (expires_at);

-- ---------------------------------------------------------------------------
-- Salón
-- ---------------------------------------------------------------------------
create table dining_tables (
    id         uuid primary key default gen_random_uuid(),
    number     integer not null unique check (number > 0),
    label      text,
    zone       text,
    capacity   integer not null default 4 check (capacity > 0),
    active     boolean not null default true,
    created_at timestamptz not null default now()
);

-- ---------------------------------------------------------------------------
-- Catálogo
-- ---------------------------------------------------------------------------
create table categories (
    id         uuid primary key default gen_random_uuid(),
    name       text not null unique,
    kind       text not null default 'food' check (kind in ('food', 'drink', 'dessert', 'ingredient', 'other')),
    sort_order integer not null default 0,
    active     boolean not null default true,
    created_at timestamptz not null default now()
);

-- product_type:
--   simple    -> se vende tal cual y descuenta 1 unidad de su propio stock
--   prepared  -> se vende y descuenta según su receta (ingredientes)
--   ingredient-> insumo, no se vende; se usa en recetas y compras
create table products (
    id           uuid primary key default gen_random_uuid(),
    category_id  uuid references categories(id) on delete set null,
    name         text not null,
    sku          text,
    description  text,
    product_type text not null default 'simple' check (product_type in ('simple', 'prepared', 'ingredient')),
    price        numeric(12,2) not null default 0 check (price >= 0),
    unit         text not null default 'unidad',
    is_sellable  boolean not null default true,
    track_stock  boolean not null default true,
    active       boolean not null default true,
    created_at   timestamptz not null default now(),
    updated_at   timestamptz not null default now()
);

create unique index products_sku_key on products (sku) where sku is not null;
create index products_category_idx on products (category_id);
create index products_active_idx on products (active);
create index products_type_idx on products (product_type);

-- ---------------------------------------------------------------------------
-- Inventario
-- ---------------------------------------------------------------------------
create table stocks (
    product_id   uuid primary key references products(id) on delete cascade,
    quantity     numeric(14,3) not null default 0,
    min_quantity numeric(14,3) not null default 0,
    unit_cost    numeric(12,4) not null default 0,
    updated_at   timestamptz not null default now()
);

create table stock_movements (
    id             uuid primary key default gen_random_uuid(),
    product_id     uuid not null references products(id) on delete restrict,
    movement_type  text not null check (movement_type in
                       ('initial', 'purchase', 'sale', 'adjustment', 'waste', 'return')),
    quantity       numeric(14,3) not null,
    unit_cost      numeric(12,4),
    reference_type text,
    reference_id   uuid,
    note           text,
    created_by     uuid references users(id) on delete set null,
    created_at     timestamptz not null default now()
);

create index stock_movements_product_idx on stock_movements (product_id, created_at desc);
create index stock_movements_reference_idx on stock_movements (reference_type, reference_id);

-- ---------------------------------------------------------------------------
-- Recetas
-- ---------------------------------------------------------------------------
create table recipes (
    id             uuid primary key default gen_random_uuid(),
    product_id     uuid not null unique references products(id) on delete cascade,
    yield_quantity numeric(14,3) not null default 1 check (yield_quantity > 0),
    notes          text,
    active         boolean not null default true,
    created_at     timestamptz not null default now(),
    updated_at     timestamptz not null default now()
);

create table recipe_items (
    id            uuid primary key default gen_random_uuid(),
    recipe_id     uuid not null references recipes(id) on delete cascade,
    ingredient_id uuid not null references products(id) on delete restrict,
    quantity      numeric(14,3) not null check (quantity > 0),
    unique (recipe_id, ingredient_id)
);

-- ---------------------------------------------------------------------------
-- Comandas
-- ---------------------------------------------------------------------------
create sequence order_number_seq start 1;

create table orders (
    id                  uuid primary key default gen_random_uuid(),
    number              bigint not null unique default nextval('order_number_seq'),
    table_id            uuid not null references dining_tables(id) on delete restrict,
    customer_first_name text not null,
    customer_last_name  text not null,
    customer_document   text,
    guests              integer not null default 1 check (guests > 0),
    status              text not null default 'draft' check (status in
                            ('draft', 'confirmed', 'preparing', 'ready', 'served',
                             'payment_pending', 'paid', 'cancelled')),
    notes               text,
    version             integer not null default 1,
    is_modified         boolean not null default false,
    total               numeric(12,2) not null default 0,
    created_by          uuid references users(id) on delete set null,
    confirmed_by        uuid references users(id) on delete set null,
    confirmed_at        timestamptz,
    modified_at         timestamptz,
    paid_at             timestamptz,
    cancelled_at        timestamptz,
    cancel_reason       text,
    created_at          timestamptz not null default now(),
    updated_at          timestamptz not null default now()
);

create index orders_table_idx on orders (table_id, created_at desc);
create index orders_status_idx on orders (status);
create index orders_created_idx on orders (created_at desc);

create table order_items (
    id                uuid primary key default gen_random_uuid(),
    order_id          uuid not null references orders(id) on delete cascade,
    product_id        uuid references products(id) on delete set null,
    product_name      text not null,
    category_kind     text,
    unit_price        numeric(12,2) not null,
    quantity          numeric(10,2) not null default 1 check (quantity > 0),
    line_total        numeric(12,2) not null,
    notes             text,
    status            text not null default 'pending' check (status in
                          ('pending', 'preparing', 'ready', 'served', 'cancelled')),
    created_version   integer not null default 1,
    cancelled_version integer,
    cancel_reason     text,
    created_by        uuid references users(id) on delete set null,
    ready_by          uuid references users(id) on delete set null,
    ready_at          timestamptz,
    created_at        timestamptz not null default now(),
    updated_at        timestamptz not null default now()
);

create index order_items_order_idx on order_items (order_id);
create index order_items_status_idx on order_items (status);

-- Bitácora de cambios de cada comanda (para la etiqueta MODIFICADA del ticket de cocina)
create table order_modifications (
    id          uuid primary key default gen_random_uuid(),
    order_id    uuid not null references orders(id) on delete cascade,
    version     integer not null,
    change_type text not null check (change_type in ('add', 'remove', 'quantity', 'cancel', 'note')),
    item_name   text not null,
    quantity    numeric(10,2),
    note        text,
    created_by  uuid references users(id) on delete set null,
    created_at  timestamptz not null default now()
);

create index order_modifications_order_idx on order_modifications (order_id, created_at);

-- ---------------------------------------------------------------------------
-- Caja y pagos
-- ---------------------------------------------------------------------------
create table cash_sessions (
    id              uuid primary key default gen_random_uuid(),
    opened_by       uuid references users(id) on delete set null,
    opened_at       timestamptz not null default now(),
    opening_amount  numeric(12,2) not null default 0,
    closed_by       uuid references users(id) on delete set null,
    closed_at       timestamptz,
    counted_amount  numeric(12,2),
    expected_amount numeric(12,2),
    difference      numeric(12,2),
    status          text not null default 'open' check (status in ('open', 'closed')),
    notes           text
);

-- Solo puede existir una caja abierta a la vez
create unique index cash_sessions_single_open on cash_sessions (status) where status = 'open';

create table payments (
    id              uuid primary key default gen_random_uuid(),
    order_id        uuid not null references orders(id) on delete restrict,
    cash_session_id uuid references cash_sessions(id) on delete set null,
    amount          numeric(12,2) not null check (amount > 0),
    method          text not null default 'cash' check (method in
                        ('cash', 'card', 'transfer', 'mobile_payment', 'other')),
    reference       text,
    status          text not null default 'paid' check (status in ('paid', 'void')),
    processed_by    uuid references users(id) on delete set null,
    paid_at         timestamptz not null default now(),
    notes           text
);

create index payments_order_idx on payments (order_id);
create index payments_paid_at_idx on payments (paid_at desc);
create index payments_session_idx on payments (cash_session_id);

create table cash_movements (
    id              uuid primary key default gen_random_uuid(),
    cash_session_id uuid not null references cash_sessions(id) on delete cascade,
    kind            text not null check (kind in ('sale', 'expense', 'deposit', 'withdrawal')),
    amount          numeric(12,2) not null check (amount > 0),
    method          text not null default 'cash',
    reference_type  text,
    reference_id    uuid,
    note            text,
    created_by      uuid references users(id) on delete set null,
    created_at      timestamptz not null default now()
);

create index cash_movements_session_idx on cash_movements (cash_session_id, created_at);

-- ---------------------------------------------------------------------------
-- Compras / requisiciones
-- ---------------------------------------------------------------------------
create table suppliers (
    id           uuid primary key default gen_random_uuid(),
    name         text not null unique,
    contact_name text,
    phone        text,
    email        text,
    notes        text,
    active       boolean not null default true,
    created_at   timestamptz not null default now()
);

create sequence requisition_number_seq start 1;

create table requisitions (
    id            uuid primary key default gen_random_uuid(),
    number        bigint not null unique default nextval('requisition_number_seq'),
    requested_by  uuid references users(id) on delete set null,
    status        text not null default 'pending' check (status in
                      ('pending', 'approved', 'rejected', 'purchased', 'received', 'cancelled')),
    priority      text not null default 'normal' check (priority in ('normal', 'urgent')),
    notes         text,
    reviewed_by   uuid references users(id) on delete set null,
    reviewed_at   timestamptz,
    review_notes  text,
    created_at    timestamptz not null default now(),
    updated_at    timestamptz not null default now()
);

create index requisitions_status_idx on requisitions (status, created_at desc);

create table requisition_items (
    id             uuid primary key default gen_random_uuid(),
    requisition_id uuid not null references requisitions(id) on delete cascade,
    product_id     uuid references products(id) on delete set null,
    product_name   text not null,
    quantity       numeric(14,3) not null check (quantity > 0),
    unit           text not null default 'unidad',
    note           text
);

create index requisition_items_req_idx on requisition_items (requisition_id);

create sequence purchase_number_seq start 1;

create table purchases (
    id             uuid primary key default gen_random_uuid(),
    number         bigint not null unique default nextval('purchase_number_seq'),
    requisition_id uuid references requisitions(id) on delete set null,
    supplier_id    uuid references suppliers(id) on delete set null,
    invoice_ref    text,
    status         text not null default 'received' check (status in ('pending', 'received', 'cancelled')),
    total          numeric(12,2) not null default 0,
    received_by    uuid references users(id) on delete set null,
    received_at    timestamptz,
    notes          text,
    created_at     timestamptz not null default now()
);

create table purchase_items (
    id          uuid primary key default gen_random_uuid(),
    purchase_id uuid not null references purchases(id) on delete cascade,
    product_id  uuid references products(id) on delete set null,
    product_name text not null,
    quantity    numeric(14,3) not null check (quantity > 0),
    unit_cost   numeric(12,4) not null default 0,
    line_total  numeric(12,2) not null default 0
);

create index purchase_items_purchase_idx on purchase_items (purchase_id);

-- ---------------------------------------------------------------------------
-- Auditoría y ajustes
-- ---------------------------------------------------------------------------
create table audit_log (
    id         bigserial primary key,
    user_id    uuid references users(id) on delete set null,
    user_name  text,
    action     text not null,
    entity     text,
    entity_id  text,
    metadata   jsonb,
    ip         text,
    created_at timestamptz not null default now()
);

create index audit_log_created_idx on audit_log (created_at desc);
create index audit_log_entity_idx on audit_log (entity, entity_id);

create table settings (
    key        text primary key,
    value      text not null,
    updated_at timestamptz not null default now()
);

insert into settings (key, value) values
    ('restaurant_name', 'Comandera'),
    ('currency_symbol', '$'),
    ('tax_rate', '0'),
    ('ticket_footer', '¡Gracias por su visita!'),
    ('strict_stock', 'false')
on conflict (key) do nothing;
