// What a laptop has, for guests and for the tests of the interpreter. `iasl laptop.asl` makes `laptop.aml`.
DefinitionBlock ("laptop.aml", "SSDT", 2, "OSDEV ", "LAPTOP  ", 1)
{
    Name (LEVL, 60)
    Name (LEFT, 45000)

    OperationRegion (SCRP, SystemMemory, 0xFED40000, 0x10)
    Field (SCRP, DWordAcc, NoLock, Preserve)
    {
        , 4,
        PART, 8,
        Offset (0x04),
        SEL, 8,
        Offset (0x08),
        DATA, 8,
    }
    IndexField (SEL, DATA, ByteAcc, NoLock, Preserve)
    {
        Offset (0x10),
        FANS, 8,
        , 4,
        HALF, 4
    }

    Method (GIVE, 2, Serialized)
    {
        Arg0 [Zero] = Arg1
        Arg0 [One] = "Model " // the caller sees the change
    }

    Scope (\_SB)
    {
        Device (ADP1)
        {
            Name (_HID, "ACPI0003")
            Method (_PSR)
            {
                Return (One)
            }
        }

        Device (BAT0)
        {
            Name (_HID, EisaId ("PNP0C0A"))
            Method (_STA)
            {
                Return (0x1F)
            }
            Method (_BIF)
            {
                Name (INFO, Package (13) {})
                GIVE (INFO, Zero)
                INFO [1] = 65000
                INFO [2] = 60000
                INFO [3] = One
                INFO [4] = 11100
                INFO [9] = Concatenate (DerefOf (INFO [1]), "")
                INFO [9] = "OS-DEV battery"
                INFO [10] = ToDecimalString (Add (12, Multiply (3, 10)))
                INFO [11] = "LION"
                INFO [12] = "OS-DEV"
                Return (INFO)
            }
            Method (_BST)
            {
                Return (Package () { One, 8000, LEFT, 11400 })
            }
        }

        Device (LID0)
        {
            Name (_HID, EisaId ("PNP0C0D"))
            Method (_LID)
            {
                Return (One)
            }
        }

        Device (LCD0)
        {
            Name (_ADR, 0x0400)
            Method (_BCL)
            {
                Return (Package () { 100, 40, 0, 20, 40, 60, 80, 100 })
            }
            Method (_BCM, 1)
            {
                LEVL = Arg0
            }
            Method (_BQC)
            {
                Return (LEVL)
            }
        }
    }

    Scope (\_TZ)
    {
        ThermalZone (THM0)
        {
            Method (_TMP)
            {
                Local0 = 0
                While (Local0 < 45)
                {
                    Local0++
                    If (Local0 == 41)
                    {
                        Break
                    }
                }
                Return (Local0 * 10 + 2732)
            }
        }
    }
}
