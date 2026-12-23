#!/usr/bin/env python3
"""The third SIM video: a machine opened from a STEP file made to move by clicking its parts, its
moves put in the steps, and the job shown to a customer. Thai captions.

    solidcraft --control 7878 &
    TUTORIAL=mover_tutorial.py NAME=mover-tutorial bash record_tutorial.sh :99 7878 OUT"""

import argparse
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from enclosure_ui_mcp import Demo  # noqa: E402
from sim_tutorial import press, run  # noqa: E402


def solids(d, points):
    """Clicks solids where they show in a 1920 x 1080 window, the second on with Ctrl."""
    for i, to in enumerate(points):
        d.glide(to, 0.5)
        d.ui("ui.click", {"x": to[0], "y": to[1], "ctrl": i > 0})
        d.mark(cursor=list(to), click=True)
        time.sleep(0.6)


def fill(d, label, text):
    d.click(d.at(handle=f"dialog:{label}"), settle=0.2)
    d.ui("ui.key", {"key": "A", "cmd": True})
    d.type(text, enter=False)
    d.wait(0.4)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--port", type=int, default=7878)
    a.add_argument("--design")
    a.add_argument("--log")
    a.add_argument("--voice")
    a = a.parse_args()
    d = Demo(a.port, None, open(a.log, "w") if a.log else None, 1.0, 3.0)
    d.ui("ui.prefs", {"language": "th", "timeline_left": False})
    d.ui("ui.home", {"open": False})
    path = os.path.join(tempfile.mkdtemp(), "machine.step")
    run(d, "file.new", {})
    run(d, "sim.gantry", {"pick": [0, 0, 240], "place": [0, 330, 240]})
    run(d, "file.export", {"path": path})
    run(d, "file.new", {})
    run(d, "file.insert_step", {"path": path})
    d.wait(4.0)
    d.ui("ui.key", {"key": "Escape"})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    d.caption("ไฟล์เครื่อง STEP ที่ยังขยับไม่ได้: ทำให้เป็นงานจำลองโดยคลิกเลือกชิ้นส่วน")
    d.click(d.at(handle="tab:SIM"), settle=0.6)
    d.click(d.at(handle="toolbar:sim.mover"), settle=0.8)
    d.wait(1.5)
    d.caption("1. คลิกชิ้นส่วนที่ขยับไปด้วยกัน (กด Ctrl ค้างเพื่อเลือกเพิ่ม)")
    solids(d, [(930, 450), (914, 512), (960, 503)])
    d.wait(1.0)
    d.caption("2. บอกทิศทาง: กดปุ่ม แล้วคลิกขอบคานที่ชุดนี้วิ่งตาม ลูกศรสีส้มบอกว่าจะไปทางไหน")
    d.click(d.at(handle="sim:mover:aim"), settle=0.5)
    solids(d, [(1050, 489)])
    d.wait(1.5)
    d.caption("3. ใส่ระยะชัก 330 มม. ตั้งชื่อ แล้วกด ทำให้ขยับ")
    fill(d, "ระยะชัก (มม.)", "330")
    fill(d, "ชื่อ", "Axis Y")
    press(d, "sim:mover:make")
    time.sleep(4.0)
    d.caption("4. ขยับให้ดูทันที ถ้าผิดทางกด กลับทิศ ถ้าถูกแล้วเพิ่มลงในขั้นตอน")
    time.sleep(2.0)
    press(d, "sim:mover:steps")
    time.sleep(3.0)
    d.caption("5. ชุดต่อไป: ก้านกับกริปเปอร์ กด เลือกทั้งกลุ่ม ให้ครบทุกชิ้น ให้ติดไปกับ Axis Y ทิศทางโปรแกรมหาให้จากก้านกลม")
    press(d, "sim:mover:next")
    time.sleep(1.0)
    solids(d, [(931, 610), (937, 657), (951, 693), (911, 675)])
    press(d, "sim:mover:group")
    time.sleep(1.0)
    fill(d, "ระยะชัก (มม.)", "90")
    fill(d, "ชื่อ", "Axis Z")
    d.click(d.at(handle="dialog:ติดไปกับ"), settle=0.6)
    d.click(d.at(handle="dialog:ติดไปกับ:Axis Y"), settle=0.4)
    press(d, "sim:mover:make")
    time.sleep(4.0)
    press(d, "sim:mover:steps")
    time.sleep(4.0)
    d.caption("6. นำเสนอลูกค้า: ใส่ชื่องานกับชื่อบริษัท แล้วกด เริ่มแสดง")
    press(d, "dialog:close")
    press(d, "sim:present")
    time.sleep(0.8)
    fill(d, "ชื่องาน", "Pick and place")
    fill(d, "บรรทัดใต้ชื่อ", "DraftNew")
    d.wait(1.0)
    d.caption("")
    press(d, "sim:present:show")
    time.sleep(12.5)
    d.ui("ui.key", {"key": "Escape"})
    time.sleep(1.0)
    d.caption("ปุ่ม ทำวิดีโอ (MP4) บันทึกแบบเดียวกันนี้เป็นไฟล์ ส่งให้ลูกค้าได้เลย")
    press(d, "sim:present")
    d.wait(4.0)


if __name__ == "__main__":
    main()
