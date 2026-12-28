macro_rules! numbers {
    ($kind:ty: $($name:ident $number:literal)*) => { $(pub const $name: $kind = $number;)* };
}

pub mod field {
    numbers! { u32:
        VPID 0x0000
        GUEST_ES_SELECTOR 0x0800 GUEST_LDTR_SELECTOR 0x080C GUEST_TR_SELECTOR 0x080E
        HOST_ES_SELECTOR 0x0C00 HOST_CS_SELECTOR 0x0C02 HOST_SS_SELECTOR 0x0C04 HOST_DS_SELECTOR 0x0C06
        HOST_FS_SELECTOR 0x0C08 HOST_GS_SELECTOR 0x0C0A HOST_TR_SELECTOR 0x0C0C
        MSR_BITMAP 0x2004 EXIT_MSR_STORE 0x2006 EXIT_MSR_LOAD 0x2008 ENTRY_MSR_LOAD 0x200A TSC_OFFSET 0x2010
        EPT_POINTER 0x201A GUEST_PHYSICAL_ADDRESS 0x2400 LINK_POINTER 0x2800 GUEST_DEBUGCTL 0x2802 GUEST_PAT 0x2804
        GUEST_EFER 0x2806 GUEST_PDPTE0 0x280A HOST_PAT 0x2C00 HOST_EFER 0x2C02
        PIN_CONTROLS 0x4000 PRIMARY_CONTROLS 0x4002 EXCEPTION_BITMAP 0x4004 EXIT_CONTROLS 0x400C
        EXIT_MSR_STORE_COUNT 0x400E EXIT_MSR_LOAD_COUNT 0x4010 ENTRY_CONTROLS 0x4012 ENTRY_MSR_LOAD_COUNT 0x4014
        ENTRY_EVENT 0x4016 ENTRY_EVENT_ERROR 0x4018 ENTRY_INSTRUCTION_LENGTH 0x401A SECONDARY_CONTROLS 0x401E
        INSTRUCTION_ERROR 0x4400 EXIT_REASON 0x4402 EXIT_EVENT 0x4404 VECTORING_EVENT 0x4408
        VECTORING_EVENT_ERROR 0x440A EXIT_INSTRUCTION_LENGTH 0x440C EXIT_INSTRUCTION_INFORMATION 0x440E
        GUEST_ES_LIMIT 0x4800 GUEST_LDTR_LIMIT 0x480C GUEST_TR_LIMIT 0x480E GUEST_GDTR_LIMIT 0x4810
        GUEST_IDTR_LIMIT 0x4812 GUEST_ES_RIGHTS 0x4814 GUEST_LDTR_RIGHTS 0x4820 GUEST_TR_RIGHTS 0x4822
        GUEST_INTERRUPTIBILITY 0x4824 GUEST_ACTIVITY 0x4826 GUEST_SYSENTER_CS 0x482A TIMER_VALUE 0x482E HOST_SYSENTER_CS 0x4C00
        CR0_MASK 0x6000 CR4_MASK 0x6002 CR0_SHADOW 0x6004 CR4_SHADOW 0x6006
        EXIT_QUALIFICATION 0x6400 GUEST_LINEAR_ADDRESS 0x640A
        GUEST_CR0 0x6800 GUEST_CR3 0x6802 GUEST_CR4 0x6804 GUEST_ES_BASE 0x6806 GUEST_FS_BASE 0x680E
        GUEST_GS_BASE 0x6810 GUEST_LDTR_BASE 0x6812
        GUEST_TR_BASE 0x6814 GUEST_GDTR_BASE 0x6816 GUEST_IDTR_BASE 0x6818 GUEST_DR7 0x681A GUEST_RSP 0x681C
        GUEST_RIP 0x681E GUEST_RFLAGS 0x6820 GUEST_PENDING_DEBUG 0x6822 GUEST_SYSENTER_ESP 0x6824
        GUEST_SYSENTER_EIP 0x6826
        HOST_CR0 0x6C00 HOST_CR3 0x6C02 HOST_CR4 0x6C04 HOST_FS_BASE 0x6C06 HOST_GS_BASE 0x6C08 HOST_TR_BASE 0x6C0A
        HOST_GDTR_BASE 0x6C0C HOST_IDTR_BASE 0x6C0E HOST_SYSENTER_ESP 0x6C10 HOST_SYSENTER_EIP 0x6C12
        HOST_RSP 0x6C14 HOST_RIP 0x6C16
    }
}

pub mod reason {
    numbers! { u32:
        EXCEPTION_OR_NMI 0 EXTERNAL_INTERRUPT 1 TRIPLE_FAULT 2 INTERRUPT_WINDOW 7 NMI_WINDOW 8 TASK_SWITCH 9 CPUID 10
        GETSEC 11 HLT 12 INVD 13 RDPMC 15 VMCALL 18 VMXON 27 CONTROL_REGISTER 28 DEBUG_REGISTER 29 IO 30 RDMSR 31
        WRMSR 32 MWAIT 36 MONITOR 39 EPT_VIOLATION 48 EPT_MISCONFIGURATION 49 INVEPT 50 TIMER 52 INVVPID 53 WBINVD 54 XSETBV 55
    }
    pub const ENTRY_FAILED: u32 = 1 << 31;
}

pub mod pin {
    pub const EXTERNAL_INTERRUPTS: u32 = 1 << 0;
    pub const NMIS: u32 = 1 << 3;
    pub const VIRTUAL_NMIS: u32 = 1 << 5;
    pub const TIMER: u32 = 1 << 6;
}

pub mod primary {
    pub const INTERRUPT_WINDOW: u32 = 1 << 2;
    pub const TSC_OFFSET: u32 = 1 << 3;
    pub const HLT: u32 = 1 << 7;
    pub const MWAIT: u32 = 1 << 10;
    pub const RDPMC: u32 = 1 << 11;
    pub const CR3_LOADS: u32 = 1 << 15;
    pub const CR3_STORES: u32 = 1 << 16;
    pub const CR8_LOADS: u32 = 1 << 19;
    pub const CR8_STORES: u32 = 1 << 20;
    pub const NMI_WINDOW: u32 = 1 << 22;
    pub const DEBUG_REGISTERS: u32 = 1 << 23;
    pub const ALL_IO: u32 = 1 << 24;
    pub const MSR_BITMAP: u32 = 1 << 28;
    pub const MONITOR: u32 = 1 << 29;
    pub const SECONDARY: u32 = 1 << 31;
}

pub mod secondary {
    pub const EPT: u32 = 1 << 1;
    pub const RDTSCP: u32 = 1 << 3;
    pub const VPID: u32 = 1 << 5;
    pub const WBINVD: u32 = 1 << 6;
    pub const UNRESTRICTED: u32 = 1 << 7;
    pub const INVPCID: u32 = 1 << 12;
}

pub mod exit {
    pub const SAVE_DEBUG: u32 = 1 << 2;
    pub const HOST_IS_64_BIT: u32 = 1 << 9;
    pub const SAVE_PAT: u32 = 1 << 18;
    pub const LOAD_PAT: u32 = 1 << 19;
    pub const SAVE_EFER: u32 = 1 << 20;
    pub const LOAD_EFER: u32 = 1 << 21;
}

pub mod entry {
    pub const LOAD_DEBUG: u32 = 1 << 2;
    pub const GUEST_IS_64_BIT: u32 = 1 << 9;
    pub const LOAD_PAT: u32 = 1 << 14;
    pub const LOAD_EFER: u32 = 1 << 15;
}

pub mod event {
    pub const EXTERNAL: u32 = 0;
    pub const NMI: u32 = 2 << 8;
    pub const EXCEPTION: u32 = 3 << 8;
    pub const KIND: u32 = 7 << 8;
    pub const HAS_ERROR: u32 = 1 << 11;
    pub const IS_VALID: u32 = 1 << 31;
}

/// The lower half of a capability register names what must be on, and the upper half what may be on.
pub fn choose(capability: u64, needed: u32, wanted: u32) -> Option<u32> {
    let (always, possible) = (capability as u32, (capability >> 32) as u32);
    (needed & !possible == 0).then_some(always | needed | wanted & possible)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_follow_what_the_cpu_can_do() {
        let capability = 0x0000_00FF_0000_0016;
        assert_eq!(choose(capability, 0x01, 0x300), Some(0x17));
        assert_eq!(choose(capability, 0x100, 0), None);
    }
}
