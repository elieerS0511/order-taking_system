alter table users
    add column permissions jsonb not null default '{}'::jsonb;

update users
set permissions = case role
    when 'admin' then jsonb_build_object(
        'view_dashboard', true,
        'view_pos', true,
        'create_orders', true,
        'cancel_orders', true,
        'manage_inventory', true,
        'manage_payments', true,
        'create_requisitions', true,
        'manage_purchases', true,
        'view_kitchen', true,
        'mark_kitchen_ready', true
    )
    when 'supervisor' then jsonb_build_object(
        'view_dashboard', true,
        'view_pos', true,
        'create_orders', true,
        'cancel_orders', true,
        'manage_inventory', true,
        'manage_payments', true,
        'create_requisitions', true,
        'manage_purchases', true,
        'view_kitchen', true,
        'mark_kitchen_ready', false
    )
    when 'cook' then jsonb_build_object(
        'view_dashboard', false,
        'view_pos', false,
        'create_orders', false,
        'cancel_orders', false,
        'manage_inventory', false,
        'manage_payments', false,
        'create_requisitions', true,
        'manage_purchases', false,
        'view_kitchen', true,
        'mark_kitchen_ready', true
    )
    else '{}'::jsonb
end;
