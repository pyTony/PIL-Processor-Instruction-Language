# Diagnosing RTL8139 startup

Enable logging in the same PowerShell session that starts PIL. From the
repository root, use a fresh filename for each run.

```powershell
$env:PIL_NET_LOG = '1'
try {
    .\target\release\pil.exe --dos-console --window --config win95.conf --net 2>&1 |
        Tee-Object -FilePath "rtl8139-$(Get-Date -Format yyyyMMdd-HHmmss).log"
} finally {
    Remove-Item Env:PIL_NET_LOG -ErrorAction SilentlyContinue
}
```

The existing switch is enabled by the presence of the environment variable,
including a value of 0. Remove it to disable logging. Use the console command
above to capture standard error. A hidden launcher may discard the output.

Look for these events in order. Values and register offsets are hexadecimal
unless indicated otherwise.

- **State attached** confirms that this build created a traced adapter. If
  missing, check the executable, `--net`, the environment and stderr capture.
- **Pci** records accesses to function 00:03.0. Register 00 contains the
  vendor and device IDs, 04 the command, 10 the I/O BAR,
  14 the memory BAR and 3c the IRQ line.
  Compare writes to later reads. PCI probing alone does not establish that
  a network driver initialized.
- **Read / Write** records port I/O or `MMIO-R` / `MMIO-W`,
  including the port or memory address, register offset,
  transfer size in bytes and value. Check reset (37), receive buffer (30),
  interrupt mask (3c), status (3e) and receive configuration (44).
- **Eeprom** decodes byte accesses to CFG9346 (50). CS and CLK show serial
  selection and clock transitions. DI and DO describe register bits only.
  The current register stores the written byte without a serial EEPROM model.
- **Irq** shows the interrupt status and mask, the configured PCI line,
  and successful IRQ11 delivery. A status bit can be masked. Writing a
  different PCI line does not reroute PIL's fixed PIC wiring.
- **nat** messages include DHCP activity once the guest transmits packets.

Each of the six RTL8139 groups reports up to 2,048 events and one limit
notice per adapter, shared across its clones. NAT logging is separate.
Tracing is diagnostic and may change host timing. Review logs before sharing.

## Linux guests using 8139too

With `--net`, PCI function 0000:00:03.0 reports 10ec:8139 revision 10
(hex). The legacy RTL8139D model exposes port I/O through BAR0 and
a 256-byte MMIO window through BAR1 (initially FEA00000h). Check bit 0
of the PCI command register for I/O and bit 1 for memory decoding. Linux
reserves revisions 20 and higher for the enhanced 8139cp driver.

If `ifconfig -a` shows no Ethernet device, check the device and driver
messages in the guest.

```sh
cat /sys/bus/pci/devices/0000:00:03.0/revision
dmesg | grep 8139
```

If the revision is 0x20, rebuild PIL with the revision fix and restart
the guest. If the driver reports a missing memory resource for region 1,
check BAR1 assignment and memory decoding before trying port I/O. For a guest with an unbound 8139too module loaded, run:

```sh
sudo modprobe -r 8139too
sudo modprobe 8139too use_io=1
ifconfig -a
```

Skip removal if the module is absent. On Tiny Core, if eth0 appears
without an IPv4 address, request one with `sudo udhcpc -i eth0`, then
test the virtual gateway with `ping -c 3 10.0.2.2`. A successful ping to
the gateway verifies local connectivity only.
