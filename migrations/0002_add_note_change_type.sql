-- Permite registrar cambios de nota en líneas existentes de la comanda.
alter table order_modifications
    drop constraint order_modifications_change_type_check;

alter table order_modifications
    add constraint order_modifications_change_type_check
        check (change_type in ('add', 'remove', 'quantity', 'cancel', 'note'));
