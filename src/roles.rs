use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Supervisor,
    Cook,
}

impl Role {
    pub fn parse(value: &str) -> Option<Role> {
        match value {
            "admin" => Some(Role::Admin),
            "supervisor" => Some(Role::Supervisor),
            "cook" => Some(Role::Cook),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Supervisor => "supervisor",
            Role::Cook => "cook",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Role::Admin => "Administrador",
            Role::Supervisor => "Supervisor",
            Role::Cook => "Cocinero",
        }
    }

    pub fn home(&self, permissions: &Permissions) -> &'static str {
        if self.is_admin() || permissions.view_dashboard {
            "/"
        } else if permissions.view_kitchen {
            "/cocina"
        } else if permissions.create_requisitions || permissions.manage_purchases {
            "/compras"
        } else if permissions.view_pos || permissions.create_orders || permissions.cancel_orders {
            "/tablero"
        } else if permissions.manage_inventory {
            "/inventario"
        } else if permissions.manage_payments {
            "/caja"
        } else {
            "/"
        }
    }

    pub fn is_admin(&self) -> bool {
        matches!(self, Role::Admin)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    pub view_dashboard: bool,
    pub view_pos: bool,
    pub create_orders: bool,
    pub cancel_orders: bool,
    pub manage_inventory: bool,
    pub manage_payments: bool,
    pub create_requisitions: bool,
    pub manage_purchases: bool,
    pub view_kitchen: bool,
    pub mark_kitchen_ready: bool,
}

impl Permissions {
    pub fn has_any_access(&self) -> bool {
        self.view_dashboard
            || self.view_pos
            || self.create_orders
            || self.cancel_orders
            || self.manage_inventory
            || self.manage_payments
            || self.create_requisitions
            || self.manage_purchases
            || self.view_kitchen
    }
}
