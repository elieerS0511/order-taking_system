use serde::Deserialize;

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

    pub fn home(&self) -> &'static str {
        match self {
            Role::Cook => "/cocina",
            _ => "/",
        }
    }

    fn at_least(&self, other: Role) -> bool {
        match (self, other) {
            (Role::Admin, _) => true,
            (Role::Supervisor, Role::Supervisor) => true,
            (Role::Cook, Role::Cook) => true,
            _ => false,
        }
    }

    pub fn is_admin(&self) -> bool {
        matches!(self, Role::Admin)
    }

    // --- capacidades -------------------------------------------------------
    pub fn can_manage_users(&self) -> bool {
        self.is_admin()
    }

    pub fn can_view_pos(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_create_orders(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_cancel_orders(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_manage_catalog(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_manage_stock(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_manage_payments(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_approve_requisitions(&self) -> bool {
        self.at_least(Role::Supervisor)
    }

    pub fn can_create_requisitions(&self) -> bool {
        true
    }

    pub fn can_view_kitchen(&self) -> bool {
        true
    }

    pub fn can_view_audit(&self) -> bool {
        self.is_admin()
    }

    pub fn can_edit_paid_orders(&self) -> bool {
        self.is_admin()
    }
}
