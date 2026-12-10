# -*- coding: utf-8 -*-
"""旧版 E40 E2E 生成类模板（可选，仅用于 ARXML 没有 E2E 定义的旧工程）。

用法：发送页「导入旧 E2E 类文件…（可选）」选择本文件（或你按此格式补全的文件）。
加载器只做 AST 解析，不会 import 本文件，所以不需要依赖、不会执行任何代码。

匹配规则（务必遵守）：
1. 顶层类里必须有 ``msg_name``，且与 DBC/ARXML 里的报文名完全一致；
2. 组里的 CRC 信号名必须以 ``Chks`` 结尾，counter 信号名必须以 ``Cntr`` 结尾；
3. 每个信号一个嵌套类，提供 ``startbit``、``length``、``sig_byteorder``
   （"Intel" 或 "Motorola"）；
4. ``e2e_profile_dict`` 的值可写 ``PROFILE_G``、``PROFILE_1``、``PROFILE_2``、
   ``PROFILE_4``、``PROFILE_5``、``PROFILE_6``、``PROFILE_7``、``PROFILE_11``、
   ``PROFILE_22``，加载时会去掉 ``PROFILE_`` 前缀；
5. 标准 Profile 建议填写 ``e2e_config_dict``；旧式 G 可以只靠信号类。

下面是一个可直接加载的示例：64 位报文，CRC 在 bit0（8 位），counter 在
bit8（4 位），两个数据信号。
"""


class ExampleMessage:
    msg_name = "ExampleMessage"

    # 组名 -> 组成员（成员名必须对应下面的嵌套类）
    sig_group_dict = {
        "ExampleGroup": ["DataA", "DataB", "ExampleChks", "ExampleCntr"],
    }

    # 组名 -> DataID（旧式 G 的 DataID，标准 Profile 也可能是 16 字节列表）
    sig_group_dataid_dict = {
        "ExampleGroup": 0x1234,
    }

    # 组名 -> E2E Profile
    e2e_profile_dict = {
        "ExampleGroup": "PROFILE_1",
    }

    # 标准 Profile 的位布局；旧式 G 可省略这个字典
    e2e_config_dict = {
        "ExampleGroup": {
            "ByteOffset": 0,
            "DataLengthBits": 64,
            "CRCOffsetBits": 0,       # CRC 在报文中的起始 bit
            "CounterOffsetBits": 8,   # counter 起始 bit
            "DataIDMode": 2,          # -1=按 Profile 默认；0=BOTH；2=LOW 等
            "DataIDList": [
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ],
        },
    }

    class DataA:
        startbit = 12
        length = 16
        sig_byteorder = "Intel"

    class DataB:
        startbit = 28
        length = 8
        sig_byteorder = "Intel"

    class ExampleChks:
        startbit = 0
        length = 8
        sig_byteorder = "Intel"

    class ExampleCntr:
        startbit = 8
        length = 4
        sig_byteorder = "Intel"
