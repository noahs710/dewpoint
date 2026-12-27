from pathlib import Path
p=Path(__file__).parent/'engine.rs'
s=p.read_text(encoding='utf-8')
needle='    #[test]fn stale_identity_and_nonphysical_devices_denied(){'
add='''    #[test]fn single_use_scope_owner_is_exact_and_weak(){
        let (s,_,curve)=fixture();let mut scope=scope(&s,&curve);
        let owner=Arc::new(StdMutex::new(Store::load_in_memory()));
        let other=Arc::new(StdMutex::new(Store::load_in_memory()));
        scope.owner=Arc::downgrade(&owner);
        assert!(scope.belongs_to(&owner));assert!(!scope.belongs_to(&other));
        drop(owner);assert!(!scope.belongs_to(&other));
    }
'''
assert needle in s;s=s.replace(needle,add+needle,1);p.write_bytes(s.encode())
