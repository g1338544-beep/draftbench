#!/usr/bin/env python3
"""How-to videos of the process simulations and of Measure, in the running app, Thai captions:

    solidcraft --control 7878 &
    KIND=form TUTORIAL=process_tutorial.py NAME=forming bash record_tutorial.sh :99 7878 OUT

KIND is form (a sheet part drawn from its blank), bend (a bent part on its press brake), cut (a plate
pierced and blanked), air (an air cylinder and a spring), fill (plastic filling a part), weld (a welding
jig's job), check (a checking fixture's) or measure."""

import argparse
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from enclosure_ui_mcp import Demo  # noqa: E402
from sim_tutorial import press, run  # noqa: E402


def look(d, yaw, pitch, distance, target):
    d.ui("ui.camera", {"yaw": yaw, "pitch": pitch, "distance": distance, "target": target})


def turn(d, yaws, pitch, distance, target, seconds):
    """The view turned slowly from one angle to another."""
    n = max(int(seconds * 15), 1)
    for i in range(n + 1):
        f = i / n
        f = f * f * (3 - 2 * f)
        look(d, yaws[0] + (yaws[1] - yaws[0]) * f, pitch, distance, target)
        time.sleep(seconds / n)


def at(d, x, y, settle=0.8):
    d.glide((x, y), 0.6)
    d.ui("ui.click", {"x": x, "y": y})
    d.mark(cursor=[x, y], click=True)
    time.sleep(settle)


def tray(d):
    """A pressed tray with a flange."""
    t = 1.2
    box = lambda c, l, w, h, n: run(d, "solid.box", {"corner": c, "length": l, "width": w, "height": h, "body_name": n})  # noqa: E731
    fillet = lambda b, e, r: run(d, "solid.fillet", {"body": b, "edges": e, "radius": r})  # noqa: E731
    box([0, 0, 0], 140, 90, 29.4, "Tray")
    fillet("Tray", [[0, 0, 15], [140, 0, 15], [0, 90, 15], [140, 90, 15]], 18)
    fillet("Tray", [[70, 0, 0]], 8)
    box([-20, -20, 28.8], 180, 130, 1.2, "Flange")
    fillet("Flange", [[-20, -20, 29.4], [160, -20, 29.4], [-20, 110, 29.4], [160, 110, 29.4]], 25)
    run(d, "solid.combine", {"target": "Tray", "tools": ["Flange"], "operation": "join"})
    box([t, t, t], 140 - 2 * t, 90 - 2 * t, 34, "In")
    fillet("In", [[t, t, 15], [140 - t, t, 15], [t, 90 - t, 15], [140 - t, 90 - t, 15]], 18 - t)
    fillet("In", [[70, t, t]], 8 - t)
    run(d, "solid.combine", {"target": "Tray", "tools": ["In"], "operation": "cut"})


def cover(d):
    """A plastic cover with ribs' worth of openings, so the flow has something to go round."""
    t = 2.5
    run(d, "solid.box", {"corner": [0, 0, 0], "length": 120, "width": 80, "height": 25, "body_name": "Cover"})
    run(d, "solid.fillet", {"body": "Cover", "edges": [[0, 0, 12], [120, 0, 12], [0, 80, 12], [120, 80, 12]], "radius": 12})
    run(d, "solid.box", {"corner": [t, t, -1], "length": 120 - 2 * t, "width": 80 - 2 * t, "height": 26 - t, "body_name": "In"})
    run(d, "solid.fillet", {"body": "In", "edges": [[t, t, 10], [120 - t, t, 10], [t, 80 - t, 10], [120 - t, 80 - t, 10]], "radius": 12 - t})
    run(d, "solid.combine", {"target": "Cover", "tools": ["In"], "operation": "cut"})
    for x, y, dia in [(85, 40, 24), (30, 58, 12), (30, 22, 12)]:
        run(d, "solid.hole", {"body": "Cover", "position": [x, y, 25], "diameter": dia, "through": True})


def start(d):
    d.ui("ui.prefs", {"language": "th", "timeline_left": False})
    d.ui("ui.home", {"open": False})
    run(d, "file.new", {})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})


def forming(d):
    start(d)
    tray(d)
    d.ui("ui.key", {"key": "Escape"})
    middle = [70, 45, 10]
    look(d, -0.6, 0.6, 330, middle)
    d.wait(1.0)
    d.caption("จำลองปั๊มขึ้นรูป: เริ่มจากชิ้นงานปั๊มที่ออกแบบเสร็จแล้ว (เปิดไฟล์ STEP ของเราเองก็ได้)")
    time.sleep(3.0)
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    d.caption("1. คลิกชิ้นงาน แล้วกด จำลองปั๊มขึ้นรูป")
    at(d, 1000, 560)
    d.click(d.at(handle="toolbar:sim.forming"), settle=1.2)
    d.caption("2. เลือกวัสดุ แล้วกด สร้างเลย: โปรแกรมทำพั้นช์ ดาย และตัวกดแผ่นให้เองจากรูปชิ้นงาน")
    time.sleep(3.0)
    press(d, "sim:make")
    look(d, -0.4, 0.34, 420, [70, 45, 30])
    d.caption("3. ผ่าครึ่งให้เห็นข้างใน: ตัวกดแผ่นลงมาจับ พั้นช์กดเหล็กยุบเข้าร่องดายทีละนิด")
    turn(d, (-0.4, -0.2), 0.34, 420, [70, 45, 30], 7.6)
    d.caption("สีเหลืองถึงแดงคือจุดที่เหล็กบางลง สีฟ้าคือหนาขึ้น จบแล้วพั้นช์ยกขึ้น เหลือชิ้นงานเต็มตัว")
    turn(d, (-0.2, -0.6), 0.5, 380, [70, 45, 25], 7.6)
    d.click(d.at(handle="sim:step:3"), settle=0.6)
    d.caption("การ์ดซ้ายล่างบอกขนาดแผ่นก่อนปั๊ม อัตราดึง แรงกด บางลงกี่ % และเสี่ยงแตกไหม (ค่าประมาณ)")
    turn(d, (-0.6, -0.2), 0.62, 330, middle, 5.0)
    d.caption("4. ใช้ในเครื่องปั๊มทั้งชุดได้ด้วย: ในขั้นตอนงานเลือก ปั๊มขึ้นรูปแผ่นเหล็ก ให้ทำพร้อมแรมลง")
    run(d, "file.new", {})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    run(d, "sim.example", {"kind": "press"})
    d.ui("ui.key", {"key": "Escape"})
    look(d, -0.6, 0.42, 420, [0, 0, 130])
    d.wait(1.5)
    press(d, "sim:play")
    time.sleep(1.8)
    d.caption("พอแรมลงถึงแผ่น แม่พิมพ์จะมองทะลุให้เห็นเหล็กข้างใน")
    time.sleep(6.5)
    press(d, "sim:play")
    d.caption("กด นำเสนอลูกค้า เพื่อฉายเต็มจอหรือทำวิดีโอ MP4 ได้เหมือนงานอื่น")
    time.sleep(3.0)


def filling(d):
    start(d)
    cover(d)
    d.ui("ui.key", {"key": "Escape"})
    middle = [60, 40, 12]
    look(d, -0.7, 0.75, 260, middle)
    d.wait(1.0)
    d.caption("จำลองพลาสติกไหล: ฝาครอบพลาสติกที่มีรู 3 รู")
    time.sleep(3.0)
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    d.caption("1. คลิกชิ้นงาน แล้วกด จำลองพลาสติกไหล")
    at(d, 880, 480)
    d.click(d.at(handle="toolbar:sim.filling"), settle=1.2)
    d.caption("2. เลือกชนิดพลาสติก แล้วกด สร้างเลย (โปรแกรมหาตำแหน่งเกทให้)")
    time.sleep(3.0)
    press(d, "sim:make")
    look(d, -0.7, 0.75, 260, middle)
    d.caption("3. เล่นให้ดูทันที: พลาสติกไหลจากเกทจนเต็ม สีบอกว่าไปถึงช้าหรือเร็ว")
    turn(d, (-0.7, -0.35), 0.75, 260, middle, 5.6)
    press(d, "sim:play")
    d.caption("จุดม่วงคือรอยประสาน จุดแดงคืออากาศขัง จุดส้มคือที่เต็มสุดท้าย (ค่าประมาณ)")
    d.click(d.at(handle="sim:step:3"), settle=0.5)
    turn(d, (-0.35, -0.9), 0.75, 260, middle, 5.0)
    d.caption("4. ในแม่พิมพ์ทั้งชุด: ปิดแม่พิมพ์ ฉีด รอเย็น เปิด กระทุ้งออก")
    run(d, "file.new", {})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    run(d, "sim.example", {"kind": "mold"})
    d.ui("ui.key", {"key": "Escape"})
    look(d, -0.9, 0.35, 620, [-40, 0, 130])
    d.wait(1.5)
    press(d, "sim:play")
    time.sleep(10.5)
    press(d, "sim:play")


def job(d, kind, title, view, seconds):
    """An example opened and its job played from start to end, its steps named by the program."""
    start(d)
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    d.caption(title)
    d.wait(1.0)
    run(d, "sim.example", {"kind": kind})
    d.ui("ui.key", {"key": "Escape"})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    look(d, *view)
    time.sleep(2.5)
    press(d, "sim:play")
    names = d.ui("engine.execute", {"command": "sim.report", "params": {"study": 1, "collisions": False}})["steps"]
    begun = time.time()
    # Short steps share a caption, so each can be read.
    told = []
    for k in (k for k in names if k["seconds"] >= 0.3):
        words = THAI.get(k["name"], k["name"])
        if told and told[-1][1] < 1.7:
            told[-1] = (told[-1][0], told[-1][1] + k["seconds"], told[-1][2] + "  →  " + words)
        else:
            told.append((k["from"], k["seconds"], words))
    for begins, _, words in told:
        while time.time() - begun < min(begins, seconds):
            time.sleep(0.03)
        d.mark(caption=words, via="")
    while time.time() - begun < seconds:
        time.sleep(0.05)
    press(d, "sim:play")


THAI = __import__("json").load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../assets/locales/th.json"), encoding="utf8"))


def welding(d):
    job(d, "weld", "จิ๊กเชื่อม: ดูลำดับการใช้งานตั้งแต่พาทเข้าจนงานเสร็จออก", (-0.6, 0.5, 700, [0, -60, 60]), 22.6)
    d.caption("ใช้กับจิ๊กของเราเอง: เพิ่มขั้น เชื่อมแนว แล้วคลิกขอบแนวเชื่อม เลือกหัวเชื่อม ใส่ขนาดกับเวลา")
    d.ui("ui.scroll", {"x": 400, "y": 940, "dy": -80})
    time.sleep(0.6)
    d.click(d.at(handle="sim:step:8"), settle=1.0)
    time.sleep(6.0)


def checking(d):
    job(d, "check", "จิ๊กเช็ค (CF): ใช้งานยังไง ทำอะไรก่อนหลัง", (-0.6, 0.62, 600, [0, -20, 40]), 21.8)
    d.caption("ค่า Gap Flush และรู วัดจากแบบ 3D จริง ตัวอย่างนี้ตั้งใจทำขอบผิดไว้ 1.4 มม. Gap 5 เลยขึ้น NG")
    d.click(d.at(handle="sim:step:7"), settle=1.0)
    time.sleep(6.0)
    d.caption("ใช้กับ CF ของเราเอง: เพิ่มขั้น เช็คงานบน CF แล้วคลิกผิวบล็อกที่หันหาชิ้นงาน กด + Gap")
    d.click(d.at(handle="sim:step:6"), settle=1.0)
    time.sleep(6.0)


def made(d):
    """Waits for the simulation just made to be there."""
    for _ in range(200):
        try:
            return d.at(handle="sim:play")
        except Exception:  # noqa: BLE001
            time.sleep(0.1)


def steps_told(d, seconds):
    """The study plays; each step's name is the caption, until `seconds`."""
    made(d)
    names = d.ui("engine.execute", {"command": "sim.report", "params": {"study": 1, "collisions": False}})["steps"]
    begun = time.time()
    for k in names:
        while time.time() - begun < min(k["from"], seconds):
            time.sleep(0.03)
        if time.time() - begun < seconds:
            d.mark(caption=THAI.get(k["name"], k["name"]), via="")
    while time.time() - begun < seconds:
        time.sleep(0.05)


def bracket(d):
    """A tray of 2 mm sheet, four walls bent up, with holes."""
    run(d, "sheet.manage_rules", {"name": "Two", "thickness": "2 mm", "k_factor": "0.44", "bend_radius": "2 mm", "active": True})
    run(d, "sketch.create", {"plane": "XY", "name": "Base"})
    run(d, "sketch.rectangle.two_point", {"p0": [0, 0], "p1": [140, 80]})
    run(d, "sketch.finish", {})
    run(d, "sheet.flange", {"sketch": "Base"})
    run(d, "sheet.flange", {"edges": [[70, 0, 2], [140, 40, 2], [70, 80, 2], [0, 40, 2]], "height": 25})
    for x, dia in [(35, 12), (70, 24), (105, 12)]:
        run(d, "solid.hole", {"body": "Body1", "position": [x, 40, 2], "diameter": dia, "through": True})
    run(d, "browser.visibility", {"folder": "sketches", "visible": False})


def bending(d):
    start(d)
    bracket(d)
    d.ui("ui.key", {"key": "Escape"})
    look(d, -0.7, 0.6, 260, [70, 40, 5])
    d.wait(1.0)
    d.caption("จำลองพับเหล็กแผ่น: เริ่มจากชิ้นงานพับที่ออกแบบเสร็จแล้ว")
    time.sleep(2.5)
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    d.caption("1. คลิกชิ้นงาน แล้วกด จำลองพับเหล็กแผ่น")
    at(d, 850, 590)
    d.click(d.at(handle="toolbar:sim.bending"), settle=1.2)
    d.caption("2. เลือกวัสดุ แล้วกด สร้างเลย: โปรแกรมคลี่แผ่น จัดลำดับพับ และทำใบมีดกับร่องวีให้เอง")
    time.sleep(3.0)
    press(d, "sim:make")
    made(d)
    look(d, -0.75, 0.36, 480, [70, 25, 40])
    steps_told(d, 18.4)
    press(d, "sim:play")
    d.click(d.at(handle="sim:step:6"), settle=0.3)
    d.caption("พับครบแล้ว ชิ้นงานกลับมาตรงกับแบบ สีแดงคือผิวที่ถูกยืด สีน้ำเงินคือผิวที่ถูกอัด")
    turn(d, (-0.75, -0.5), 0.45, 400, [70, 30, 20], 3.0)
    d.click(d.at(handle="sim:step:3"), settle=0.6)
    look(d, -0.75, 0.36, 480, [70, 25, 40])
    d.caption("การ์ดซ้ายล่างบอก มุมที่ต้องกดเผื่อดีดกลับ แรงพับ ปากร่องวี ความยาวปีก และขนาดแผ่นเปล่า (ค่าประมาณ)")
    time.sleep(6.0)


def cutting(d):
    start(d)
    run(d, "solid.box", {"corner": [-60, -40, 0], "length": 120, "width": 80, "height": 2, "body_name": "Plate"})
    run(d, "solid.fillet", {"body": "Plate", "edges": [[-60, -40, 1], [60, -40, 1], [-60, 40, 1], [60, 40, 1]], "radius": 14})
    for x, y, dia in [(0, 0, 34), (-42, -22, 9), (42, -22, 9), (-42, 22, 9), (42, 22, 9)]:
        run(d, "solid.hole", {"body": "Plate", "position": [x, y, 2], "diameter": dia, "through": True})
    d.ui("ui.key", {"key": "Escape"})
    look(d, -0.6, 0.7, 250, [0, 0, 0])
    d.wait(1.0)
    d.caption("จำลองตัดเจาะแผ่น: ชิ้นงานแผ่นเรียบ มีรู 5 รู")
    time.sleep(2.5)
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    d.caption("1. คลิกชิ้นงาน แล้วกด จำลองตัดเจาะแผ่น")
    at(d, 1080, 660)
    d.click(d.at(handle="toolbar:sim.cutting"), settle=1.2)
    d.caption("2. เลือกวัสดุ แล้วกด สร้างเลย: โปรแกรมทำพั้นช์กับดายจากเส้นรอบรูปชิ้นงานให้เอง")
    time.sleep(3.0)
    press(d, "sim:make")
    made(d)
    look(d, -0.45, 0.2, 470, [-55, 0, 45])
    steps_told(d, 7.2)
    press(d, "sim:play")
    for t, words, view in [
        (2, "ผ่าดายให้เห็นข้างใน: พั้นช์เจาะทะลุ เศษเหล็กร่วงลงใต้ดาย", (-0.45, 0.14, 330, [-110, 0, 35])),
        (3, "ป้อนแถบไปอีกสเตชัน แล้วตัดขอบ ชิ้นงานหล่นลงมา", (-0.45, 0.2, 420, [-20, 0, 40])),
    ]:
        d.click(d.at(handle=f"sim:step:{t - 1}"), settle=0.3)
        look(d, *view)
        d.caption(words)
        press(d, "sim:play")
        time.sleep(2.9)
        press(d, "sim:play")
    d.click(d.at(handle="sim:step:4"), settle=0.3)
    look(d, -0.45, 0.2, 200, [0, 0, 5])
    d.caption("ขอบตัด: แถบเงาคือช่วงตัดเรียบ แถบเข้มคือช่วงฉีกขาด การ์ดบอกแรง ช่องว่าง และใช้เหล็กคุ้มกี่ % (ค่าประมาณ)")
    time.sleep(6.0)


def actuators(d):
    start(d)
    d.ui("ui.key", {"key": "Escape"})
    d.click(d.at(handle="tab:SIM"), settle=0.8)
    for pick, words, view, play in [
        (0, "กระบอกลมสองทาง: ใส่ขนาดกระบอก ก้าน ระยะชัก แรงดันลม แล้วกด สร้างเลย", (-0.5, 0.3, 400, [20, 0, 35]), 9.6),
        (1, "แบบสปริงดันกลับ: ลมดันออก พอปล่อยลม สปริงดันก้านกลับเอง", (-0.5, 0.3, 520, [30, 0, 35]), 9.6),
        (2, "สปริงกด: ขดยุบจริง แรงเพิ่มตามระยะที่กด", (-0.5, 0.25, 420, [0, 0, 90]), 10.0),
    ]:
        run(d, "file.new", {})
        run(d, "browser.visibility", {"folder": "origin", "visible": False})
        d.ui("ui.key", {"key": "Escape"})
        d.click(d.at(handle="toolbar:sim.actuator"), settle=1.0)
        d.caption(words)
        if pick:
            x, y = d.at(handle="sim:form:0")
            at(d, x, y)
            at(d, x, y + 30 + 28 * pick)
        time.sleep(1.5)
        press(d, "sim:make")
        made(d)
        look(d, *view)
        time.sleep(1.0)
        time.sleep(play)
    d.caption("สีสปริงบอกว่ายุบไปแค่ไหน ถ้ายุบเกิน 80 % หรือขดชนกัน โปรแกรมจะเตือน")
    time.sleep(5.0)


def measure(d):
    start(d)
    path = os.path.join(tempfile.mkdtemp(), "plate.stl")
    run(d, "solid.box", {"corner": [0, 0, 0], "length": 100, "width": 60, "height": 12, "body_name": "Plate"})
    run(d, "solid.hole", {"body": "Plate", "position": [25, 30, 12], "diameter": 16, "through": True})
    run(d, "solid.hole", {"body": "Plate", "position": [75, 30, 12], "diameter": 10, "through": True})
    run(d, "file.export", {"path": path})
    run(d, "file.new", {})
    run(d, "browser.visibility", {"folder": "origin", "visible": False})
    run(d, "file.insert_mesh", {"path": path})
    d.ui("ui.key", {"key": "Escape"})
    look(d, -0.6, 0.8, 130, [50, 30, 6])
    d.wait(1.5)
    d.caption("คำสั่งวัดแบบใหม่ ใช้กับไฟล์ STL ได้ด้วย (เมื่อก่อนไฟล์แบบนี้จับได้แค่ทั้งผิว)")
    time.sleep(3.0)
    d.click(d.at(handle="toolbar:inspect.measure"), settle=1.0)
    d.caption("รูถึงรู: กดปุ่ม แล้วคลิกตรงไหนก็ได้ในรู ได้ระยะศูนย์กลางทันที")
    press(d, "measure:mode:3")
    at(d, 750, 410)
    at(d, 1167, 610)
    time.sleep(3.5)
    d.caption("ขอบถึงขอบ")
    press(d, "measure:mode:2")
    at(d, 800, 695)
    at(d, 1215, 370)
    time.sleep(3.0)
    d.caption("จุดถึงจุด: จับมุม กลางขอบ หรือศูนย์กลางรู")
    press(d, "measure:mode:1")
    at(d, 1205, 896)
    at(d, 1545, 541)
    time.sleep(3.0)
    d.caption("ผิวถึงผิว: หมุนงานไปคลิกอีกด้านได้")
    press(d, "measure:mode:4")
    at(d, 900, 790)
    turn(d, (-0.6, 2.6), 0.8, 130, [50, 30, 6], 2.0)
    time.sleep(0.5)
    at(d, 765, 745)
    time.sleep(3.5)
    d.caption("วัดอะไรก็ได้: คลิกชิ้นเดียวบอกขนาดเลย เช่น คลิกขอบรูได้ Ø และ R")
    look(d, -0.6, 0.8, 130, [50, 30, 6])
    press(d, "measure:mode:0")
    at(d, 832, 410)
    time.sleep(4.0)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--port", type=int, default=7878)
    a.add_argument("--design")
    a.add_argument("--log")
    a.add_argument("--voice")
    a = a.parse_args()
    d = Demo(a.port, None, open(a.log, "w") if a.log else None, 1.0, 3.0)
    {"form": forming, "bend": bending, "cut": cutting, "air": actuators, "fill": filling, "weld": welding, "check": checking, "measure": measure}[os.environ.get("KIND", "form")](d)


if __name__ == "__main__":
    main()
