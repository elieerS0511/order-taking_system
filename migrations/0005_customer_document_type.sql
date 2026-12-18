alter table orders
    add column customer_document_type text
    check (customer_document_type in ('V', 'E', 'J'));
