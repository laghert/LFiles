use gtk4::gio;
use gtk4::prelude::*;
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

pub fn register_file_manager1(on_open_uri: impl Fn(String) + 'static) -> Option<gio::OwnerId> {
    let node = gio::DBusNodeInfo::for_xml(FM1_XML).ok()?;
    let iface = node.lookup_interface("org.freedesktop.FileManager1")?;
    let cb = Rc::new(on_open_uri);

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
                    if let Some(first) = uris.first() {
                        let target = if method == "ShowFolders" {
                            first.clone()
                        } else {
                            let f = gio::File::for_uri(first);
                            f.parent()
                                .map(|p| p.uri().to_string())
                                .unwrap_or_else(|| first.clone())
                        };
                        cb_c(target);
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
