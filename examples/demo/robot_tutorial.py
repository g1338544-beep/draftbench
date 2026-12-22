#!/usr/bin/env python3
"""The second SIM video: a robot cell (six-axis arm, machine tool, curved conveyor, counters),
leading the robot by its hand, and running a line live by its switches. Thai captions.

    solidcraft --control 7878 &
    TUTORIAL=robot_tutorial.py NAME=robot-tutorial bash record_tutorial.sh :99 7878 OUT"""

import argparse
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from enclosure_ui_mcp import Demo  # noqa: E402
from sim_tutorial import camera, form, pick, play, press, run  # noqa: E402


def hide(d):
    for folder in ("origin", "joints"):
        run(d, "browser.visibility", {"folder": folder, "visible": False})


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
    run(d, "file.new", {})
    d.wait(1.0)

    d.caption("เซลล์หุ่นยนต์ 6 แกน ป้อนเครื่อง CNC: เปิดจากตัวอย่างพร้อมเล่น")
    d.click(d.at(handle="tab:SIM"), settle=0.6)
    d.click(d.at(handle="toolbar:sim.example"), settle=0.5)
    pick(d, 0, "ตัวอย่าง", "หุ่นยนต์ป้อนเครื่อง CNC")
    d.click(d.at(handle="sim:make"), settle=1.0)
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    camera(d, 2.5, 0.62, 3500, [200, 110, 330])
    d.wait(1.0)

    d.caption("1. กดเล่น: เซนเซอร์หยุดสายพาน หุ่นยนต์หยิบ ประตูเปิด วางในเครื่อง กัดงาน แล้วเอาออก")
    play(d, 13.0)
    d.caption("2. ชิ้นงานไหลโค้งไปที่เก็บ มุมซ้ายบนคือตัวนับ: ชิ้นงาน รอบ และชิ้นต่อชั่วโมง")
    play(d, 6.0)
    d.caption("3. ตรวจชนทั้งรอบ: แขน ประตู โต๊ะ และรั้ว มีอะไรชนกันไหม")
    press(d, "sim:check")
    d.at(handle="sim:close_result")
    d.wait(4.0)
    d.click(d.at(handle="sim:close_result"), settle=0.3)

    d.caption("4. สร้างหุ่นยนต์เอง: กด แขนหุ่นยนต์ 6 แกน ใส่ฐานกับระยะเอื้อม แล้วกด สร้างเลย")
    run(d, "file.new", {})
    d.wait(1.0)
    form(d, "sim.robot", {})
    hide(d)
    camera(d, -0.9, 0.35, 2600, [250, 0, 420])
    d.caption("5. ลากที่มือหุ่นยนต์: ข้อต่อทั้ง 6 คำนวณให้เอง ปลายมือชี้ลงตลอด")
    for goal in ([620, 250, 330], [420, -420, 460], [560, 0, 300]):
        now = [float(x) for x in d.ui("ui.at", {"world": tip(d)})]
        to = [float(x) for x in d.ui("ui.at", {"world": goal})]
        d.drag(now, to, steps=40)
        d.wait(1.2)

    d.caption("6. โหมดสด / PLC: เปิดไลน์ตัวอย่าง แล้วกด โหมดสด / PLC")
    run(d, "file.new", {})
    d.wait(1.0)
    d.click(d.at(handle="toolbar:sim.example"), settle=0.5)
    d.click(d.at(handle="sim:make"), settle=1.0)
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    camera(d, 0.75, 0.55, 2050, [-60, 150, 240])
    d.click(d.at(handle="toolbar:sim.live"), settle=0.4)
    d.wait(1.5)
    d.caption("7. กดสวิตช์เองได้ทีละตัว: สายพานเดินแล้วหยุดเองที่เซนเซอร์ กริปเปอร์ลง จับ ยก ย้าย")
    for name, until in (
        ("Infeed", "S1"),
        ("Gantry Lift", "Gantry Lift out"),
        ("Gantry Grip", "Gantry Grip holds"),
        ("Gantry Lift", "Gantry Lift back"),
        ("Gantry Travel", "Gantry Travel out"),
    ):
        at = d.at(handle=f"sim:live:{name}")
        if d.pos != tuple(at):
            d.glide(at, 0.5)
            d.pos = tuple(at)
            time.sleep(0.4)
        d.ui("ui.click", {"x": at[0], "y": at[1]})
        d.mark(cursor=list(at), click=True)
        for _ in range(400):
            if any(h["name"] == f"sim:live:on:{until}" for h in d.ui("ui.handles", {"prefix": f"sim:live:on:{until}"})):
                break
            time.sleep(0.02)
        time.sleep(0.8)
    d.caption("8. ให้ PLC สั่งแทน: ใส่ IP แล้วกด เชื่อมต่อ (Modbus TCP ใช้ได้ในเวอร์ชันพีซี)")
    to = d.at(handle="sim:live:connect")
    d.glide(to, 0.6)
    d.wait(4.0)
    d.caption("")


def tip(d):
    """A point on the robot's hand, now."""
    p = run(d, "joint.reach", {"occurrence": "Robot Hand", "point": [0, 0, 0], "joints": []})
    return p["point"]


if __name__ == "__main__":
    main()
