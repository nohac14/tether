use super::*;
use crate::interfaces::{BindingPlan, DefaultExclusion, NetworkProfile};
use std::num::{NonZeroU16, NonZeroU64};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::Networking::NetworkListManager::{
    NLM_NETWORK_CATEGORY, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED, NLM_NETWORK_CATEGORY_PRIVATE,
    NLM_NETWORK_CATEGORY_PUBLIC,
};
use windows::Win32::Networking::WinSock::{
    IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0, IpDadStateTentative, SOCKADDR_IN, SOCKADDR_IN6,
    SOCKADDR_IN6_0, SOCKADDR_INET,
};
use windows::core::GUID;

fn wifi_row(index: u32, flags: u8) -> MIB_IF_ROW2 {
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: NET_LUID_LH {
            Value: index.into(),
        },
        InterfaceGuid: GUID::from_u128(index.into()),
        InterfaceIndex: index,
        Type: IF_TYPE_IEEE80211,
        OperStatus: IfOperStatusUp,
        AdminStatus: NET_IF_ADMIN_STATUS_UP,
        MediaConnectState: MediaConnectStateConnected,
        ..Default::default()
    };
    row.Alias[0] = u16::from(b'w');
    row.InterfaceAndOperStatusFlags._bitfield = flags;
    row
}

fn dhcp_row(index: u32) -> MIB_UNICASTIPADDRESS_ROW {
    MIB_UNICASTIPADDRESS_ROW {
        InterfaceLuid: NET_LUID_LH {
            Value: index.into(),
        },
        InterfaceIndex: index,
        Address: SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes([192, 0, 2, 42]),
                    },
                },
                ..Default::default()
            },
        },
        OnLinkPrefixLength: 25,
        DadState: IpDadStatePreferred,
        ValidLifetime: 10,
        PreferredLifetime: 5,
        SuffixOrigin: IP_SUFFIX_DHCP,
        ..Default::default()
    }
}

#[test]
fn public_wifi_consent_requires_matching_evidence_and_cannot_be_saved() {
    let sample = |network, evidence: Option<u8>| {
        let mut profiles = Profiles::new();
        profiles
            .entry(1)
            .or_default()
            .observe(network, NLM_NETWORK_CATEGORY_PUBLIC)
            .unwrap();
        let records =
            translate_records(&[wifi_row(1, HARDWARE_INTERFACE)], &[dhcp_row(1)], profiles)
                .unwrap();
        assert_eq!(records[0].profiles.single_network(), Some(network));
        let ipv4 = |octets| SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(octets),
                    },
                },
                ..Default::default()
            },
        };
        let mut route = windows::Win32::NetworkManagement::IpHelper::MIB_IPFORWARD_ROW2 {
            InterfaceLuid: NET_LUID_LH { Value: 1 },
            InterfaceIndex: 1,
            NextHop: ipv4([192, 0, 2, 1]),
            ..Default::default()
        };
        route.DestinationPrefix.Prefix = ipv4([0; 4]);
        let lookup = |_, index| {
            assert_eq!(index, 1);
            evidence.map(|value| [2, 0, 0, 0, 0, value])
        };
        assert!(continuity::from_routes(&records, &[route, route], lookup).is_empty());
        let networks = continuity::from_routes(&records, &[route], lookup);
        split_evidence(records, networks)
    };
    let mut provider = WindowsInterfaceProvider::default();
    let port = NonZeroU16::new(54321).unwrap();
    let generation = NonZeroU64::new(1).unwrap();
    let snapshot = provider.publish(Ok(sample(1, Some(9)))).unwrap();
    let record = &snapshot.records()[0];
    let revision = snapshot.revision();
    assert!(record.can_trust_for_session());
    assert_eq!(snapshot.startup_network(record.id()), None);
    assert!(
        snapshot
            .approve(revision, std::slice::from_ref(record.id()), port)
            .is_err()
    );
    assert!(snapshot.approve_for_session(revision, 1, port).is_err());
    let approval = snapshot.approve_for_session(revision, 0, port).unwrap();
    for automatic in [false, true] {
        assert!(
            approval
                .project_settings(&tether_config::DesktopSettings::default(), automatic)
                .is_err()
        );
    }
    let same = provider.publish(Ok(sample(1, Some(9)))).unwrap();
    assert_eq!(same.revision(), revision);
    assert!(BindingPlan::new(same, &approval, generation).is_ok());
    let changed = provider.publish(Ok(sample(1, Some(10)))).unwrap();
    assert!(BindingPlan::new(changed, &approval, generation).is_err());
    assert!(changed.approve_for_session(revision, 0, port).is_err());
    let updated = changed.revision();
    let moved = provider.publish(Ok(sample(2, Some(10)))).unwrap();
    assert_ne!(moved.revision(), updated);
    let unavailable = provider.publish(Ok(sample(2, None))).unwrap();
    assert!(!unavailable.records()[0].can_trust_for_session());
    assert!(
        unavailable
            .approve_for_session(unavailable.revision(), 0, port)
            .is_err()
    );
    let returned = provider.publish(Ok(sample(1, Some(9)))).unwrap();
    assert!(BindingPlan::new(returned, &approval, generation).is_err());
}

#[test]
fn private_wifi_survives_a_large_filter_stack_without_losing_address_conflicts() {
    let mut rows: Vec<_> = (1..=80).map(|i| wifi_row(i, FILTER_INTERFACE)).collect();
    assert!(rows.len() > MAX_INTERFACES && rows.len() < MAX_NATIVE_INTERFACES);
    rows.push(wifi_row(81, HARDWARE_INTERFACE));
    let sample = |addresses: &[_]| {
        let mut profiles = Profiles::new();
        profiles
            .entry(81)
            .or_default()
            .observe(1, NLM_NETWORK_CATEGORY_PRIVATE)
            .unwrap();
        NetworkSample {
            records: translate_records(&rows, addresses, profiles).unwrap(),
            ..Default::default()
        }
    };
    let mut provider = WindowsInterfaceProvider::default();
    let snapshot = provider.publish(Ok(sample(&[dhcp_row(81)]))).unwrap();
    let [wifi] = snapshot.records() else {
        panic!("expected just the physical adapter")
    };
    assert_eq!(wifi.status().kind, InterfaceKind::WiFi);
    assert_eq!(wifi.default_exclusion(), None);
    let port = NonZeroU16::new(55001).unwrap();
    let generation = NonZeroU64::new(1).unwrap();
    let id = wifi.id().clone();
    let approve = |snapshot: &InterfaceSnapshot| {
        snapshot
            .approve(snapshot.revision(), std::slice::from_ref(&id), port)
            .unwrap()
    };
    let approval = approve(snapshot);
    let plan = BindingPlan::new(snapshot, &approval, generation).unwrap();
    assert_eq!(plan.bind_addresses().len(), 1);
    let conflict = provider
        .publish(Ok(sample(&[dhcp_row(81), dhcp_row(2)])))
        .unwrap();
    assert_eq!(conflict.records().len(), 2);
    assert!(matches!(
        BindingPlan::new(conflict, &approval, generation),
        Err(InterfaceError::StaleInventory)
    ));
    assert!(matches!(
        BindingPlan::new(conflict, &approve(conflict), generation),
        Err(InterfaceError::DuplicateAddress)
    ));
}

#[test]
fn full_native_table_keeps_all_real_adapters_even_when_they_come_last() {
    let limit = u32::try_from(MAX_NATIVE_INTERFACES).unwrap();
    let filters = limit - u32::try_from(MAX_INTERFACES).unwrap();
    let rows = (1..=limit)
        .map(|index| {
            wifi_row(
                index,
                if index <= filters {
                    FILTER_INTERFACE
                } else {
                    HARDWARE_INTERFACE
                },
            )
        })
        .collect::<Vec<_>>();
    let records = translate_records(&rows, &[dhcp_row(limit)], Profiles::new()).unwrap();
    assert_eq!(records.len(), MAX_INTERFACES);
    assert_eq!(records.last().unwrap().interface.addresses().len(), 1);
}

#[test]
fn real_adapter_overflow_and_inconsistent_filter_addresses_still_fail_closed() {
    let rows: Vec<_> = (1..=65).map(|i| wifi_row(i, HARDWARE_INTERFACE)).collect();
    assert!(matches!(
        translate_records(&rows, &[], Profiles::new()),
        Err(InterfaceError::InventoryLimit)
    ));
    let mut mismatch = dhcp_row(1);
    mismatch.InterfaceIndex = 2;
    assert!(matches!(
        translate_records(
            &[wifi_row(1, FILTER_INTERFACE)],
            &[mismatch],
            Profiles::new()
        ),
        Err(InterfaceError::ProviderChanged)
    ));
}

#[test]
fn only_preferred_non_temporary_native_addresses_are_usable() {
    let mut row = dhcp_row(1);
    let address = translate_address(&row).unwrap();
    assert_eq!(address.address(), Ipv4Addr::new(192, 0, 2, 42));
    assert_eq!(address.prefix_len(), 25);
    assert!(address.is_usable());
    row.SuffixOrigin = IP_SUFFIX_RANDOM;
    assert_eq!(
        translate_address(&row).unwrap().state(),
        AddressState::Temporary
    );
    row.SuffixOrigin = IP_SUFFIX_MANUAL;
    row.DadState = IpDadStateTentative;
    assert_eq!(
        translate_address(&row).unwrap().state(),
        AddressState::Ineligible
    );
    row.DadState = IpDadStatePreferred;
    row.SkipAsSource = true;
    assert!(!translate_address(&row).unwrap().is_usable());
    row.SkipAsSource = false;
    row.OnLinkPrefixLength = 64;
    let v6 = Ipv6Addr::new(0xfd00, 1, 0, 0, 0, 0, 0, 1);
    let mut v6_socket = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_addr: IN6_ADDR {
            u: IN6_ADDR_0 { Byte: v6.octets() },
        },
        ..Default::default()
    };
    row.Address = SOCKADDR_INET { Ipv6: v6_socket };
    assert!(translate_address(&row).unwrap().is_usable());
    v6_socket.Anonymous = SOCKADDR_IN6_0 { sin6_scope_id: 3 };
    row.Address = SOCKADDR_INET { Ipv6: v6_socket };
    assert!(!translate_address(&row).unwrap().is_usable());
    row.Address = SOCKADDR_INET {
        si_family: AF_UNSPEC,
    };
    assert_eq!(
        translate_address(&row),
        Err(InterfaceError::ProviderUnavailable)
    );
}

#[test]
fn stable_adapter_identity_does_not_grant_unknown_network_trust() {
    let mut row = MIB_IF_ROW2 {
        InterfaceGuid: GUID::from_u128(1),
        InterfaceIndex: 4,
        Type: IF_TYPE_ETHERNET_CSMACD,
        OperStatus: IfOperStatusUp,
        AdminStatus: NET_IF_ADMIN_STATUS_UP,
        MediaConnectState: MediaConnectStateConnected,
        ..Default::default()
    };
    row.Alias[0] = u16::from(b'e');
    row.InterfaceAndOperStatusFlags._bitfield = HARDWARE_INTERFACE;
    let addresses = vec![
        AssignedAddress::new(
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42)),
            25,
            AddressState::Preferred,
        )
        .unwrap(),
    ];
    let record =
        translate_interface(&row, 1, addresses.clone(), AdapterProfiles::default()).unwrap();
    assert_eq!(record.interface.persistence(), IdentityPersistence::Stable);
    assert_eq!(record.interface.status().kind, InterfaceKind::Ethernet);
    assert_eq!(record.interface.status().profile, NetworkProfile::Unknown);
    assert_eq!(
        record.interface.default_exclusion(),
        Some(DefaultExclusion::UnknownProfile)
    );
    row.InterfaceAndOperStatusFlags._bitfield = HARDWARE_INTERFACE | FILTER_INTERFACE;
    let filtered =
        translate_interface(&row, 1, addresses.clone(), AdapterProfiles::default()).unwrap();
    assert_eq!(filtered.interface.status().kind, InterfaceKind::Virtual);
    row.InterfaceAndOperStatusFlags._bitfield = HARDWARE_INTERFACE | LINK_UNAVAILABLE;
    let stopped = translate_interface(&row, 1, addresses, AdapterProfiles::default()).unwrap();
    assert_eq!(stopped.interface.status().link, LinkState::Down);
}

#[test]
fn profile_change_or_timeout_retires_the_approval_revision() {
    let mut row = MIB_IF_ROW2 {
        InterfaceGuid: GUID::from_u128(1),
        InterfaceIndex: 4,
        Type: IF_TYPE_ETHERNET_CSMACD,
        OperStatus: IfOperStatusUp,
        AdminStatus: NET_IF_ADMIN_STATUS_UP,
        MediaConnectState: MediaConnectStateConnected,
        ..Default::default()
    };
    row.Alias[0] = u16::from(b'e');
    row.InterfaceAndOperStatusFlags._bitfield = HARDWARE_INTERFACE;
    let records = |network, profile| {
        let address = AssignedAddress::new(
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42)),
            25,
            AddressState::Preferred,
        )
        .unwrap();
        let mut profiles = AdapterProfiles::default();
        profiles.observe(network, profile).unwrap();
        NetworkSample {
            records: vec![translate_interface(&row, 1, vec![address], profiles).unwrap()],
            ..Default::default()
        }
    };
    let mut provider = WindowsInterfaceProvider::default();
    let snapshot = provider
        .publish(Ok(records(1, NLM_NETWORK_CATEGORY_PRIVATE)))
        .unwrap();
    assert_eq!(snapshot.records()[0].default_exclusion(), None);
    let revision = snapshot.revision();
    let same = provider
        .publish(Ok(records(1, NLM_NETWORK_CATEGORY_PRIVATE)))
        .unwrap();
    assert_eq!(same.revision(), revision);
    let moved = provider
        .publish(Ok(records(2, NLM_NETWORK_CATEGORY_PRIVATE)))
        .unwrap();
    assert_ne!(moved.revision(), revision);
    let public = provider
        .publish(Ok(records(2, NLM_NETWORK_CATEGORY_PUBLIC)))
        .unwrap();
    assert_eq!(
        public.records()[0].default_exclusion(),
        Some(DefaultExclusion::PublicProfile)
    );
    let public_revision = public.revision();
    assert_eq!(
        provider
            .publish(Err(InterfaceError::ProviderTimedOut))
            .unwrap_err(),
        InterfaceError::ProviderTimedOut
    );
    assert!(provider.inventory().current().is_none());
    let recovered = provider
        .publish(Ok(records(2, NLM_NETWORK_CATEGORY_PUBLIC)))
        .unwrap();
    assert_ne!(recovered.revision(), public_revision);
    let domain = provider
        .publish(Ok(records(2, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED)))
        .unwrap()
        .revision();
    let unknown = provider
        .publish(Ok(records(2, NLM_NETWORK_CATEGORY(10))))
        .unwrap();
    assert_eq!(
        unknown.records()[0].status().profile,
        NetworkProfile::Unknown
    );
    assert_ne!(unknown.revision(), domain);
}
