import os
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class PlotTest(unittest.TestCase):
    def test_graph_live_log(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "PILdos-perf-test.csv"
            cmd = [sys.executable, str(ROOT / "tools/plot_perf.py")]
            header = ("elapsed_s,interval_s,msteps_s,avg_msteps_s,run_pct,file_pct,"
                      "draw_pct,cap_pct,wait_pct,other_pct,hd0_read,hd0_write,"
                      "hd1_read,hd1_write,cd_read,cd_write,native_pct,block_pct,"
                      "ins_block,blocks_run,decode_pct,cs_ip\n")
            log.write_text(header)
            self.assertNotEqual(subprocess.run(cmd, cwd=folder, capture_output=True).returncode, 0)
            row = "2,2,1.5,2,80,10,5,0,0,5,512,512,,,2048,0,100,,,,,0001:0000002A\n"
            log.write_text(header + row + "6" + row[1:] + "7,1,")
            subprocess.run(cmd, cwd=folder, check=True, capture_output=True)
            chart = ET.parse(log.with_suffix(".svg"))
            labels = " ".join(chart.getroot().itertext())
            self.assertIn("CD read", labels)
            self.assertNotIn("HD1 read", labels)
            self.assertIn("Trailing average", labels)
            lines = [p for p in chart.iter("{http://www.w3.org/2000/svg}path") if p.get("fill") == "none"]
            self.assertTrue(lines)
            self.assertTrue(all(p.get("d").count("M") == 2 for p in lines))

            self.assertNotIn("Window frames/s", labels)
            extra = "window_fps,convert_ms,submit_ms,input_mean_ms,input_max_ms"
            log.write_text(header.rstrip() + "," + extra + "\n" +
                           row.rstrip() + ",20,4,1,7,9\n")
            subprocess.run(cmd, cwd=folder, check=True, capture_output=True)
            chart = ET.parse(log.with_suffix(".svg"))
            labels = " ".join(chart.getroot().itertext())
            self.assertIn("Window frames/s", labels)
            self.assertIn("Conversion", labels)
            self.assertIn("Input to frame", labels)

            extra_async = extra + ",presented_frames,dropped_frames,present_ms,dirty_rows,total_rows,dirty_pct"
            log.write_text(header.rstrip() + "," + extra_async + "\n" +
                           row.rstrip() + ",20,4,1,7,9,18,2,6.5,240,960,25.00\n")
            subprocess.run(cmd, cwd=folder, check=True, capture_output=True)
            chart = ET.parse(log.with_suffix(".svg"))
            labels = " ".join(chart.getroot().itertext())
            self.assertIn("Present", labels)
            self.assertIn("Dirty rows", labels)

            self.assertNotIn("Bulk LFB", labels)
            guest = ("lfb_fill_bytes,lfb_copy_bytes,lfb_upload_bytes,lfb_skipped_upload_bytes,"
                     "lfb_readback_bytes,ps2_irq12,com1_irq4")
            log.write_text(header.rstrip() + "," + guest + "\n" +
                           row.rstrip() + ",4194304,0,0,0,0,40,0\n")
            subprocess.run(cmd, cwd=folder, check=True, capture_output=True)
            chart = ET.parse(log.with_suffix(".svg"))
            labels = list(chart.getroot().itertext())
            self.assertIn("Bulk LFB · MiB/s", labels)
            self.assertIn("2.1", labels)  # 4 MiB over two seconds with 5% headroom
            self.assertIn("PS/2 IRQ12", labels)
            self.assertIn("21", labels)

            current = log.with_name("PILpc-perf-test.csv")
            current.write_bytes(log.read_bytes())
            os.utime(log, (1, 1))
            subprocess.run(cmd, cwd=folder, check=True, capture_output=True)
            self.assertTrue(current.with_suffix(".svg").is_file())
