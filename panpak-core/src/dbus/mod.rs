// SPDX-License-Identifier: MIT OR Apache-2.0
//! A small D-Bus client for the outer stub: wire format and a blocking connection.
//! See `wire` for the limits that make the reader safe on input that is not trusted.

mod auth;
mod conn;
mod proxy;
mod route;
mod rules;
mod systemd;
mod wire;

pub use auth::{ServerAuth, Step as AuthStep};
pub use conn::{address_path, guard_real_bus, Connection, DbusError, Reply};
pub use proxy::{
    find_proxy, parse_version, proxy_status, proxy_status_cached, proxy_version,
    session_bus_exists, session_bus_path, ProxyStatus, MIN_PROXY,
};
pub use route::{
    key_shape_ok, mpris_alias, ClientId, Config as RouterConfig, Msg, Out, Router,
    MAX_MESSAGE as ROUTER_MAX_MESSAGE, MPRIS_PREFIX, OPENURI_IFACE, REGISTRY_IFACE,
};
pub use rules::{
    a11y_proxy_args, check_dbus_own, id_own_problem, mpris_alias_for, own_name_problem, proxy_args,
    router_config, BusNeeds, MAX_OWN, PORTAL, TRAY_WATCHER,
};
#[cfg(test)]
pub use systemd::own_manager_name;
pub use systemd::{
    attach_processes, grant_document, manager_on_bus, portal_id_from_unit, scope_name,
    service_properties, start_scope, start_service, unit_active_state, DocumentGrant, NO_SUCH_UNIT,
    UNIT_EXISTS,
};
pub use wire::{
    check_elem, check_signature, check_single, encode_message, encode_with_body, message_len,
    parse_head, parse_message, split_signature, valid_dotted_name, valid_object_path, Head, Limits,
    Message, Reader, TooManyElements, Value, Writer, CALL, ERROR, RETURN, SIGNAL,
};
