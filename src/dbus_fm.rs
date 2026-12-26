use gtk4::gio;
use std::rc::Rc;

const FM1_XML: &str = r#"<node>
  <interface name="org.freedesktop.FileManager1">
    <method name="ShowFolders">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItems">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItemProperties">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
  </interface>
</node>"#;

pub enum Fm1Request {
    ShowFolders(Vec<String>),
    ShowItems(Vec<String>),
    ShowItemProperties(Vec<String>),
}

pub fn register_file_manager1(on_request: impl Fn(Fm1Request) + 'static) -> Option<gio::OwnerId> {
    let node = gio::DBusNodeInfo::for_xml(FM1_XML).ok()?;
    let iface = node.lookup_interface("org.freedesktop.FileManager1")?;
    let cb = Rc::new(on_request);

    let owner = gio::bus_own_name(
        gio::BusType::Session,
        "org.freedesktop.FileManager1",
        gio::BusNameOwnerFlags::NONE,
        move |conn, _| {
            let cb_c = cb.clone();
            let _ = conn
                .register_object("/org/freedesktop/FileManager1", &iface)
                .method_call(move |_, _, _, _, method, params, invocation| {
                    let uris: Vec<String> = params
                        .child_value(0)
                        .get::<Vec<String>>()
                        .unwrap_or_default();
                    if !uris.is_empty() {
                        match method {
                            "ShowFolders" => cb_c(Fm1Request::ShowFolders(uris)),
                            "ShowItems" => cb_c(Fm1Request::ShowItems(uris)),
                            "ShowItemProperties" => cb_c(Fm1Request::ShowItemProperties(uris)),
                            _ => {}
                        }
                    }
                    invocation.return_value(None);
                })
                .build();
        },
        |_, _| {},
        |_, _| {},
    );
    Some(owner)
}
