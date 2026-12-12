alter table stock_movements
    drop constraint stock_movements_movement_type_check;

alter table stock_movements
    add constraint stock_movements_movement_type_check
    check (movement_type in
        ('initial', 'purchase', 'sale', 'adjustment', 'waste', 'return', 'production'));

create table production_batches (
    id         uuid primary key default gen_random_uuid(),
    product_id uuid not null references products(id) on delete restrict,
    quantity   numeric(14,3) not null check (quantity > 0),
    created_by uuid references users(id) on delete set null,
    notes      text,
    created_at timestamptz not null default now()
);

create index production_batches_product_idx
    on production_batches (product_id, created_at desc);
