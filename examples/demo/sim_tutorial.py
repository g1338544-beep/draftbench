#!/usr/bin/env python3
"""A how-to video for the SIM tab, step by step in the running app: a pick-and-place line made
from nothing (two conveyors, a gantry gripper, a sensor, the parts), its steps written by Auto
Steps, played, walked through, one step changed and the whole cycle checked; then the ready
stamping press and injection mold.

    solidcraft --control 7878 &
    python3 examples/demo/sim_tutorial.py --port 7878 --log steps.log

Captions are Thai (the person this was made for); there is no voice-over."""

import argparse
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from enclosure_ui_mcp import Demo  # noqa: E402


def run(d, command, params):
    return d.ui("engine.execute", {"command": command, "params": params})


def form(d, command, values, settle=1.0):
    """A machine's form from its ribbon button, its fields set, then Make it."""
    d.click(d.at(handle=f"toolbar:{command}"), settle=0.5)
    for i, text in values.items():
        d.click(d.at(handle=f"sim:form:{i}"), settle=0.15)
        d.ui("ui.key", {"key": "A", "cmd": True})
        d.type(text, enter=False)
        d.wait(0.2)
    d.wait(0.6)
    d.click(d.at(handle="sim:make"), settle=0.4)
    d.wait(settle)


def pick(d, row, label, option):
    """One option of a form's drop-down, by clicks."""
    d.click(d.at(handle=f"sim:form:{row}"), settle=0.6)
    d.click(d.at(handle=f"dialog:{label}:{option}"), settle=0.4)


def play(d, seconds):
    press(d, "sim:play")
    time.sleep(seconds)
    press(d, "sim:play")
    d.wait(0.4)


def press(d, handle):
    """A click while the panel plays (the camera and handles never settle then)."""
    to = d.at(handle=handle)
    d.glide(to, 0.4)
    d.ui("ui.click", {"x": to[0], "y": to[1]})
    d.mark(cursor=list(to), click=True)
    time.sleep(0.2)


def camera(d, yaw, pitch, distance=None, target=None):
    """Turn to a view in small steps (the app has no animated camera of its own)."""
    now = d.ui("ui.camera", {})
    end = {"yaw": yaw, "pitch": pitch, "distance": distance or now["distance"], "target": target or now["target"]}
    for k in range(1, 21):
        f = k / 20
        f = f * f * (3 - 2 * f)
        mix = lambda a, b: a + (b - a) * f  # noqa: E731
        p = {k2: mix(now[k2], end[k2]) for k2 in ("yaw", "pitch", "distance")}
        p["target"] = [mix(a, b) for a, b in zip(now["target"], end["target"])]
        d.ui("ui.camera", p)
        time.sleep(0.04)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--port", type=int, default=7878)
    a.add_argument("--design")
    a.add_argument("--log")
    a.add_argument("--voice")
    a = a.parse_args()
    log = open(a.log, "w") if a.log else None
    d = Demo(a.port, None, log, 1.0, 3.0)
    d.ui("ui.prefs", {"language": "th", "timeline_left": False})
    d.ui("ui.home", {"open": False})
    run(d, "file.new", {})
    d.wait(1.0)

    d.caption("สร้างไลน์หยิบวางอัตโนมัติในโปรแกรมเรา ตั้งแต่เริ่มจนชิมได้ทุกขั้นตอน")
    d.click(d.at(handle="tab:SIM"), settle=0.6)
    d.wait(1.5)

    d.caption("1. คอนเวเยอร์ตัวที่ 1 (สายพาน): ใส่จุดเริ่มและความยาว แล้วกด สร้างเลย")
    form(d, "sim.conveyor", {1: "-540, 0, 200", 3: "690"})

    d.caption("2. คอนเวเยอร์ตัวที่ 2 (ลูกกลิ้ง): วางขนานกัน ห่าง 330 มม.")
    d.click(d.at(handle="toolbar:sim.conveyor"), settle=0.5)
    pick(d, 0, "ชนิด", "ลูกกลิ้ง")
    for i, text in {1: "-150, 330, 200", 3: "840"}.items():
        d.click(d.at(handle=f"sim:form:{i}"), settle=0.15)
        d.ui("ui.key", {"key": "A", "cmd": True})
        d.type(text, enter=False)
        d.wait(0.2)
    d.click(d.at(handle="sim:make"), settle=0.4)
    d.wait(1.0)

    d.caption("3. แกนหยิบวางพร้อมกริปเปอร์: บอกจุดหยิบกับจุดวาง โปรแกรมสร้างข้อต่อให้ครบ")
    form(d, "sim.gantry", {})
    d.wait(1.5)

    d.caption("4. เซนเซอร์ลำแสง: ชิ้นงานบังลำแสงเมื่อไร สายพานหยุดเมื่อนั้น")
    form(d, "sim.sensor", {})
    d.wait(1.5)

    d.caption("5. วางชิ้นงาน 3 ชิ้นบนสายพาน (แต่ละชิ้นเป็น Component ของตัวเอง)")
    for k, x in enumerate([-200, -340, -480]):
        name = f"Part {k + 1}"
        run(d, "component.create", {"name": name})
        run(d, "solid.cylinder", {"base": [x, 0, 200], "diameter": 50, "height": 40, "operation": "new", "body_name": f"{name} body"})
        run(d, "solid.cylinder", {"base": [x, 0, 199], "diameter": 25, "height": 42, "operation": "cut", "targets": [f"{name} body"]})
        run(d, "appearance.assign", {"bodies": [f"{name} body"], "color": "#f08a24"})
        run(d, "component.activate", {"component": "root"})
        d.wait(0.6)
    d.click(d.at(handle="tab:SIM"), settle=0.4)
    d.wait(1.0)

    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    run(d, "browser.visibility", {"folder": "joints", "visible": False})
    camera(d, 0.75, 0.55, 2050, [-60, 150, 240])

    d.caption("6. กด จัดขั้นตอนให้อัตโนมัติ: โปรแกรมเขียนลำดับงานให้ทั้งหมด 33 ขั้น")
    d.click(d.at(handle="toolbar:sim.auto"), settle=0.8)
    d.wait(2.5)

    d.caption("7. กดเล่น: ชิ้นงานไหลมา เซนเซอร์สั่งหยุด กริปเปอร์หยิบ แล้ววางอีกสายพาน")
    play(d, 17.5)

    d.caption("8. ชิมทีละขั้น: คลิกขั้นไหนในรายการ ภาพไปที่ขั้นนั้นทันที")
    for i in (1, 2, 3, 5, 6, 7):
        d.click(d.at(handle=f"sim:step:{i}"), settle=0.3)
        d.wait(0.9)

    d.caption("9. แก้ขั้นตอน: ขั้นที่ 6 ช้าไป เปลี่ยนเวลาเป็น 0.5 วินาที แล้วกด Enter")
    d.click(d.at(handle="sim:step:6"), settle=0.3)
    d.click(d.at(handle="sim:field:Time (s)"), settle=0.2)
    d.ui("ui.key", {"key": "A", "cmd": True})
    d.type("0.5")
    d.wait(1.5)

    d.caption("10. ลากบนแถบเวลา: ดูจังหวะไหนก็ได้ ส้ม = ถูกจับ เขียว = ไหลบนสายพาน")
    x, y = d.at(handle="sim:time")
    d.drag((x - 380, y), (x + 260, y), steps=70)
    d.wait(5.0)

    d.caption("11. ตรวจชน + รอบเวลา: ดูว่ามีอะไรชนกันไหม และทำได้กี่รอบต่อชั่วโมง")
    press(d, "sim:check")
    d.at(handle="sim:close_result")  # waits for the result
    d.wait(6.0)
    d.click(d.at(handle="sim:close_result"), settle=0.3)

    for option, text, view in [
        ("ปั๊มขึ้นรูป", "12. ตัวอย่างพร้อมเล่น: เครื่องปั๊มขึ้นรูป ป้อนแผ่น กด ขึ้นรูป กระทุ้งออก", (0.6, 0.38)),
        ("แม่พิมพ์ฉีด", "13. ตัวอย่างพร้อมเล่น: แม่พิมพ์ฉีด ปิดพิมพ์ ฉีด เปิด กระทุ้งชิ้นงานออก", (0.6, 0.42)),
    ]:
        d.caption(text)
        run(d, "file.new", {})
        run(d, "browser.visibility", {"folder": "origin", "visible": False})
        d.wait(0.6)
        d.click(d.at(handle="tab:SIM"), settle=0.4)
        d.click(d.at(handle="toolbar:sim.example"), settle=0.5)
        pick(d, 0, "ตัวอย่าง", option)
        d.click(d.at(handle="sim:make"), settle=0.8)
        camera(d, *view)
        d.ui("ui.view", {"view": "fit"})
        d.wait(0.6)
        play(d, 13.0)

    d.caption("เสร็จแล้ว: บันทึกเป็นวิดีโอ หรือพิมพ์ใบขั้นตอน PDF ได้จากปุ่มบนแถบ")
    d.wait(3.5)
    d.caption("")


if __name__ == "__main__":
    main()
