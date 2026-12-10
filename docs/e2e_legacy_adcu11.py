# -*- coding: utf-8 -*-
"""Legacy E2E class file generated from adcu11.arxml (optional).

Load it from the send page: 导入旧 E2E 类文件…（可选）。
ARXML already parses E2E; this file is for legacy projects or diffing.
"""


class BcmZCUCANFD1Fr18:
    msg_name = 'BcmZCUCANFD1Fr18'
    # id=0x82 chn=0 len=64
    sig_group_dict = {'VehMtnSt_BCM_ADCU11': ['isVehMtnStChks_0_Chks', 'isVehMtnStCntr_0_Cntr', 'isVehMtnStVehMtnSt_0'], 'VehSpdLgt_BCM_ADCU11': ['isVehSpdLgtA_0', 'isVehSpdLgtChks_0_Chks', 'isVehSpdLgtCntr_0_Cntr', 'isVehSpdLgtQf_0'], 'BrkSysCylPMst_BCM_ADCU11': ['isBrkSysCylPMstAct_0', 'isBrkSysCylPMstTar_0', 'isBrkSysCylPMstVirt_0', 'isBrkSysCylPMstChks_0_Chks', 'isBrkSysCylPMstCntr_0_Cntr', 'isBrkSysCylPMstActQf_0', 'isBrkSysCylPMstVirtQf_0'], 'EscSt_BCM_ADCU11': ['isEscStChks_0_Chks', 'isEscStCntr_0_Cntr', 'isEscStEscSt_0'], 'BrkSysSts_BCM_ADCU11': ['isBrkSysStsADL3BrkFallBck', 'isBrkSysStsBrkSysCapability', 'isBrkSysStsCntr', 'isBrkSysStsChks', 'isBrkSysStsBrkDegradation', 'isBrkSysStsBrkSysModCfmd'], 'BCMChassisResdSig1_BCM_ADCU11': ['isBCMChassisResdSig1SafetyUInt16', 'isBCMChassisResdSig1SafetyChks', 'isBCMChassisResdSig1SafetyCntr', 'isBCMChassisResdSig1SafetyUInt4'], 'BCMChassisResdSig2_BCM_ADCU11': ['isBCMChassisResdSig2SafetyUInt16', 'isBCMChassisResdSig2SafetyChks', 'isBCMChassisResdSig2SafetyCntr', 'isBCMChassisResdSig2SafetyUInt4'], 'BCMChassisResdSig3_BCM_ADCU11': ['isBCMChassisResdSig3SafetyUInt16', 'isBCMChassisResdSig3SafetyChks', 'isBCMChassisResdSig3SafetyCntr', 'isBCMChassisResdSig3SafetyUInt4'], 'BCMChassisCANFD2ResdSig1_BCM_ADCU11': ['isBCMChassisCANFD2ResdSig1SafetyUInt16', 'isBCMChassisCANFD2ResdSig1SafetyChks', 'isBCMChassisCANFD2ResdSig1SafetyCntr', 'isBCMChassisCANFD2ResdSig1SafetyUInt4'], 'BCMChassisCANFD2ResdSig2_BCM_ADCU11': ['isBCMChassisCANFD2ResdSig2SafetyUInt16', 'isBCMChassisCANFD2ResdSig2SafetyChks', 'isBCMChassisCANFD2ResdSig2SafetyCntr', 'isBCMChassisCANFD2ResdSig2SafetyUInt4']}
    sig_group_dataid_dict = {'VehMtnSt_BCM_ADCU11': 54, 'VehSpdLgt_BCM_ADCU11': 55, 'BrkSysCylPMst_BCM_ADCU11': 183, 'EscSt_BCM_ADCU11': 127, 'BrkSysSts_BCM_ADCU11': 1095, 'BCMChassisResdSig1_BCM_ADCU11': 6612, 'BCMChassisResdSig2_BCM_ADCU11': 6613, 'BCMChassisResdSig3_BCM_ADCU11': 6614, 'BCMChassisCANFD2ResdSig1_BCM_ADCU11': 6624, 'BCMChassisCANFD2ResdSig2_BCM_ADCU11': 6625}
    e2e_profile_dict = {'VehMtnSt_BCM_ADCU11': 'PROFILE_G', 'VehSpdLgt_BCM_ADCU11': 'PROFILE_G', 'BrkSysCylPMst_BCM_ADCU11': 'PROFILE_G', 'EscSt_BCM_ADCU11': 'PROFILE_G', 'BrkSysSts_BCM_ADCU11': 'PROFILE_G', 'BCMChassisResdSig1_BCM_ADCU11': 'PROFILE_G', 'BCMChassisResdSig2_BCM_ADCU11': 'PROFILE_G', 'BCMChassisResdSig3_BCM_ADCU11': 'PROFILE_G', 'BCMChassisCANFD2ResdSig1_BCM_ADCU11': 'PROFILE_G', 'BCMChassisCANFD2ResdSig2_BCM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'VehMtnSt_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VehSpdLgt_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BrkSysCylPMst_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'EscSt_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BrkSysSts_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BCMChassisResdSig1_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BCMChassisResdSig2_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BCMChassisResdSig3_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BCMChassisCANFD2ResdSig1_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BCMChassisCANFD2ResdSig2_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isVehMtnStChks_0_Chks:
        startbit = 415
        length = 8
        sig_byteorder = 'Motorola'

    class isVehMtnStCntr_0_Cntr:
        startbit = 423
        length = 4
        sig_byteorder = 'Motorola'

    class isVehMtnStVehMtnSt_0:
        startbit = 419
        length = 3
        sig_byteorder = 'Motorola'

    class isVehSpdLgtA_0:
        startbit = 382
        length = 15
        sig_byteorder = 'Motorola'

    class isVehSpdLgtChks_0_Chks:
        startbit = 399
        length = 8
        sig_byteorder = 'Motorola'

    class isVehSpdLgtCntr_0_Cntr:
        startbit = 407
        length = 4
        sig_byteorder = 'Motorola'

    class isVehSpdLgtQf_0:
        startbit = 403
        length = 2
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstAct_0:
        startbit = 231
        length = 10
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstTar_0:
        startbit = 237
        length = 10
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstVirt_0:
        startbit = 243
        length = 10
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstChks_0_Chks:
        startbit = 249
        length = 8
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstCntr_0_Cntr:
        startbit = 257
        length = 4
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstActQf_0:
        startbit = 269
        length = 2
        sig_byteorder = 'Motorola'

    class isBrkSysCylPMstVirtQf_0:
        startbit = 267
        length = 2
        sig_byteorder = 'Motorola'

    class isEscStChks_0_Chks:
        startbit = 343
        length = 8
        sig_byteorder = 'Motorola'

    class isEscStCntr_0_Cntr:
        startbit = 351
        length = 4
        sig_byteorder = 'Motorola'

    class isEscStEscSt_0:
        startbit = 347
        length = 3
        sig_byteorder = 'Motorola'

    class isBrkSysStsADL3BrkFallBck:
        startbit = 430
        length = 1
        sig_byteorder = 'Motorola'

    class isBrkSysStsBrkSysCapability:
        startbit = 429
        length = 2
        sig_byteorder = 'Motorola'

    class isBrkSysStsCntr:
        startbit = 427
        length = 4
        sig_byteorder = 'Motorola'

    class isBrkSysStsChks:
        startbit = 439
        length = 8
        sig_byteorder = 'Motorola'

    class isBrkSysStsBrkDegradation:
        startbit = 447
        length = 4
        sig_byteorder = 'Motorola'

    class isBrkSysStsBrkSysModCfmd:
        startbit = 443
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig1SafetyUInt16:
        startbit = 71
        length = 16
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig1SafetyChks:
        startbit = 87
        length = 8
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig1SafetyCntr:
        startbit = 95
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig1SafetyUInt4:
        startbit = 91
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig2SafetyUInt16:
        startbit = 103
        length = 16
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig2SafetyChks:
        startbit = 119
        length = 8
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig2SafetyCntr:
        startbit = 127
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig2SafetyUInt4:
        startbit = 123
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig3SafetyUInt16:
        startbit = 135
        length = 16
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig3SafetyChks:
        startbit = 151
        length = 8
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig3SafetyCntr:
        startbit = 159
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisResdSig3SafetyUInt4:
        startbit = 155
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig1SafetyUInt16:
        startbit = 7
        length = 16
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig1SafetyChks:
        startbit = 23
        length = 8
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig1SafetyCntr:
        startbit = 31
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig1SafetyUInt4:
        startbit = 27
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig2SafetyUInt16:
        startbit = 39
        length = 16
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig2SafetyChks:
        startbit = 55
        length = 8
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig2SafetyCntr:
        startbit = 63
        length = 4
        sig_byteorder = 'Motorola'

    class isBCMChassisCANFD2ResdSig2SafetyUInt4:
        startbit = 59
        length = 4
        sig_byteorder = 'Motorola'

class BcmZCUCANFD1Fr03:
    msg_name = 'BcmZCUCANFD1Fr03'
    # id=0x1E3 chn=0 len=64
    sig_group_dict = {'EscWarnIndcnReq_BCM_ADCU11': ['isEscWarnIndcnReqChks', 'isEscWarnIndcnReqCntr', 'isEscWarnIndcnReqEscWarnIndcnReq']}
    sig_group_dataid_dict = {'EscWarnIndcnReq_BCM_ADCU11': 102}
    e2e_profile_dict = {'EscWarnIndcnReq_BCM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'EscWarnIndcnReq_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isEscWarnIndcnReqChks:
        startbit = 167
        length = 8
        sig_byteorder = 'Motorola'

    class isEscWarnIndcnReqCntr:
        startbit = 175
        length = 4
        sig_byteorder = 'Motorola'

    class isEscWarnIndcnReqEscWarnIndcnReq:
        startbit = 171
        length = 2
        sig_byteorder = 'Motorola'

class BcmZCUCANFD1Fr17:
    msg_name = 'BcmZCUCANFD1Fr17'
    # id=0x10A chn=0 len=64
    sig_group_dict = {'EpbSts_BCM_ADCU11': ['isEpbStsChks_0_Chks', 'isEpbStsCntr_0_Cntr', 'isEpbStsEpbSts_0']}
    sig_group_dataid_dict = {'EpbSts_BCM_ADCU11': 132}
    e2e_profile_dict = {'EpbSts_BCM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'EpbSts_BCM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isEpbStsChks_0_Chks:
        startbit = 127
        length = 8
        sig_byteorder = 'Motorola'

    class isEpbStsCntr_0_Cntr:
        startbit = 135
        length = 4
        sig_byteorder = 'Motorola'

    class isEpbStsEpbSts_0:
        startbit = 131
        length = 4
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr02:
    msg_name = 'ZcudZCUCANFD1Fr02'
    # id=0x106 chn=0 len=64
    sig_group_dict = {'BltLockStSafeAtDrvr_SRS_ADCU11': ['isBltLockStSafeAtDrvrChks', 'isBltLockStSafeAtDrvrCntr', 'isBltLockStSafeAtDrvrBltLockSt1', 'isBltLockStSafeAtDrvrBltLockStErrSts'], 'AccrPedlRat_XCU_ADCU11': ['isAccrPedlRatAccrPedlRat', 'isAccrPedlRatChks', 'isAccrPedlRatCntr'], 'StandStillMgrStsForHld_ZCUD_ADCU11': ['isStandStillMgrStsForHldChks_0_Chks', 'isStandStillMgrStsForHldCntr_0_Cntr', 'isStandStillMgrStsForHld1_0'], 'SpdCtrlLgtGroup_ZCUD_ADCU11': ['isSpdCtrlLgtGroupSpdCtrlActLgt', 'isSpdCtrlLgtGroupChks', 'isSpdCtrlLgtGroupCntr', 'isSpdCtrlLgtGroupSpdCtrlSts'], 'DrvrDecelReq_ZCUD_ADCU11': ['isDrvrDecelReqChks', 'isDrvrDecelReqFloat8', 'isDrvrDecelReqCntr']}
    sig_group_dataid_dict = {'BltLockStSafeAtDrvr_SRS_ADCU11': 1036, 'AccrPedlRat_XCU_ADCU11': 868, 'StandStillMgrStsForHld_ZCUD_ADCU11': 1096, 'SpdCtrlLgtGroup_ZCUD_ADCU11': 6840, 'DrvrDecelReq_ZCUD_ADCU11': 27}
    e2e_profile_dict = {'BltLockStSafeAtDrvr_SRS_ADCU11': 'PROFILE_G', 'AccrPedlRat_XCU_ADCU11': 'PROFILE_G', 'StandStillMgrStsForHld_ZCUD_ADCU11': 'PROFILE_G', 'SpdCtrlLgtGroup_ZCUD_ADCU11': 'PROFILE_G', 'DrvrDecelReq_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'BltLockStSafeAtDrvr_SRS_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AccrPedlRat_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'StandStillMgrStsForHld_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SpdCtrlLgtGroup_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DrvrDecelReq_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isBltLockStSafeAtDrvrChks:
        startbit = 47
        length = 8
        sig_byteorder = 'Motorola'

    class isBltLockStSafeAtDrvrCntr:
        startbit = 55
        length = 4
        sig_byteorder = 'Motorola'

    class isBltLockStSafeAtDrvrBltLockSt1:
        startbit = 51
        length = 1
        sig_byteorder = 'Motorola'

    class isBltLockStSafeAtDrvrBltLockStErrSts:
        startbit = 50
        length = 1
        sig_byteorder = 'Motorola'

    class isAccrPedlRatAccrPedlRat:
        startbit = 7
        length = 15
        sig_byteorder = 'Motorola'

    class isAccrPedlRatChks:
        startbit = 8
        length = 8
        sig_byteorder = 'Motorola'

    class isAccrPedlRatCntr:
        startbit = 16
        length = 4
        sig_byteorder = 'Motorola'

    class isStandStillMgrStsForHldChks_0_Chks:
        startbit = 191
        length = 8
        sig_byteorder = 'Motorola'

    class isStandStillMgrStsForHldCntr_0_Cntr:
        startbit = 199
        length = 4
        sig_byteorder = 'Motorola'

    class isStandStillMgrStsForHld1_0:
        startbit = 195
        length = 3
        sig_byteorder = 'Motorola'

    class isSpdCtrlLgtGroupSpdCtrlActLgt:
        startbit = 127
        length = 13
        sig_byteorder = 'Motorola'

    class isSpdCtrlLgtGroupChks:
        startbit = 130
        length = 8
        sig_byteorder = 'Motorola'

    class isSpdCtrlLgtGroupCntr:
        startbit = 138
        length = 4
        sig_byteorder = 'Motorola'

    class isSpdCtrlLgtGroupSpdCtrlSts:
        startbit = 150
        length = 2
        sig_byteorder = 'Motorola'

    class isDrvrDecelReqChks:
        startbit = 167
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrDecelReqFloat8:
        startbit = 175
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrDecelReqCntr:
        startbit = 183
        length = 4
        sig_byteorder = 'Motorola'

class DhuZCUCANFD1Fr04:
    msg_name = 'DhuZCUCANFD1Fr04'
    # id=0x105 chn=0 len=64
    sig_group_dict = {'MobDevRPAReq1_TCAM_ADCU11': ['isMobDevRPAReq1Chks', 'isMobDevRPAReq1Cntr', 'isMobDevRPAReq1RPAOutModeSubT', 'isMobDevRPAReq1MobDevSts', 'isMobDevRPAReq1RPAReq', 'isMobDevRPAReq1RSPACtrl'], 'MAC_TCAM_ADCU11': ['isMACChks', 'isMACdata0', 'isMACdata1', 'isMACdata2', 'isMACdata3', 'isMACdata4', 'isMACdata5', 'isMACCntr']}
    sig_group_dataid_dict = {'MobDevRPAReq1_TCAM_ADCU11': 8028, 'MAC_TCAM_ADCU11': 8031}
    e2e_profile_dict = {'MobDevRPAReq1_TCAM_ADCU11': 'PROFILE_G', 'MAC_TCAM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'MobDevRPAReq1_TCAM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'MAC_TCAM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isMobDevRPAReq1Chks:
        startbit = 199
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAReq1Cntr:
        startbit = 207
        length = 4
        sig_byteorder = 'Motorola'

    class isMobDevRPAReq1RPAOutModeSubT:
        startbit = 203
        length = 4
        sig_byteorder = 'Motorola'

    class isMobDevRPAReq1MobDevSts:
        startbit = 215
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAReq1RPAReq:
        startbit = 223
        length = 4
        sig_byteorder = 'Motorola'

    class isMobDevRPAReq1RSPACtrl:
        startbit = 219
        length = 3
        sig_byteorder = 'Motorola'

    class isMACChks:
        startbit = 231
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata0:
        startbit = 239
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata1:
        startbit = 247
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata2:
        startbit = 255
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata3:
        startbit = 263
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata4:
        startbit = 271
        length = 8
        sig_byteorder = 'Motorola'

    class isMACdata5:
        startbit = 279
        length = 8
        sig_byteorder = 'Motorola'

    class isMACCntr:
        startbit = 287
        length = 4
        sig_byteorder = 'Motorola'

class DhuZCUCANFD1Fr03:
    msg_name = 'DhuZCUCANFD1Fr03'
    # id=0x56 chn=0 len=64
    sig_group_dict = {'MobDevRPAAuthResp1_TCAM_ADCU11': ['isMobDevRPAAuthResp1Chks', 'isMobDevRPAAuthResp1X', 'isMobDevRPAAuthResp1Y', 'isMobDevRPAAuthResp1Answer', 'isMobDevRPAAuthResp1Cntr'], 'CameraDHUFault_DHU_ADCU11': ['isCameraDHUFaultChks', 'isCameraDHUFaultCntr', 'isCameraDHUFaultImgSnsrWrg', 'isCameraDHUFaultTransPathWrg']}
    sig_group_dataid_dict = {'MobDevRPAAuthResp1_TCAM_ADCU11': 8029, 'CameraDHUFault_DHU_ADCU11': 10449}
    e2e_profile_dict = {'MobDevRPAAuthResp1_TCAM_ADCU11': 'PROFILE_G', 'CameraDHUFault_DHU_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'MobDevRPAAuthResp1_TCAM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'CameraDHUFault_DHU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isMobDevRPAAuthResp1Chks:
        startbit = 383
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthResp1X:
        startbit = 391
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthResp1Y:
        startbit = 399
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthResp1Answer:
        startbit = 407
        length = 9
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthResp1Cntr:
        startbit = 414
        length = 4
        sig_byteorder = 'Motorola'

    class isCameraDHUFaultChks:
        startbit = 423
        length = 8
        sig_byteorder = 'Motorola'

    class isCameraDHUFaultCntr:
        startbit = 431
        length = 4
        sig_byteorder = 'Motorola'

    class isCameraDHUFaultImgSnsrWrg:
        startbit = 427
        length = 1
        sig_byteorder = 'Motorola'

    class isCameraDHUFaultTransPathWrg:
        startbit = 426
        length = 1
        sig_byteorder = 'Motorola'

class DhuZCUCANFD1Fr14:
    msg_name = 'DhuZCUCANFD1Fr14'
    # id=0x1F8 chn=0 len=64
    sig_group_dict = {'GuestrSts1_TCAM_ADCU11': ['isGuestrSts1Chks', 'isGuestrSts1Cntr', 'isGuestrSts1Validity']}
    sig_group_dataid_dict = {'GuestrSts1_TCAM_ADCU11': 8030}
    e2e_profile_dict = {'GuestrSts1_TCAM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'GuestrSts1_TCAM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isGuestrSts1Chks:
        startbit = 223
        length = 8
        sig_byteorder = 'Motorola'

    class isGuestrSts1Cntr:
        startbit = 231
        length = 4
        sig_byteorder = 'Motorola'

    class isGuestrSts1Validity:
        startbit = 227
        length = 1
        sig_byteorder = 'Motorola'

class ZcupZCUCANFD1ResdFr01:
    msg_name = 'ZcupZCUCANFD1ResdFr01'
    # id=0x136 chn=0 len=64
    sig_group_dict = {'ZCUPResdSig28Safety_ZCUP_ADCU11': ['isZCUPResdSig28SafetyCntr', 'isZCUPResdSig28SafetyChks', 'isZCUPResdSig28SafetyUInt32']}
    sig_group_dataid_dict = {'ZCUPResdSig28Safety_ZCUP_ADCU11': 8104}
    e2e_profile_dict = {'ZCUPResdSig28Safety_ZCUP_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'ZCUPResdSig28Safety_ZCUP_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isZCUPResdSig28SafetyCntr:
        startbit = 467
        length = 4
        sig_byteorder = 'Motorola'

    class isZCUPResdSig28SafetyChks:
        startbit = 479
        length = 8
        sig_byteorder = 'Motorola'

    class isZCUPResdSig28SafetyUInt32:
        startbit = 487
        length = 32
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr01:
    msg_name = 'ZcudZCUCANFD1Fr01'
    # id=0x61 chn=0 len=64
    sig_group_dict = {'EngSt1WdSts_XCU_ADCU11': ['isEngSt1WdStsChks', 'isEngSt1WdStsCntr', 'isEngSt1WdStsEngSt1WdSts'], 'VehModMngtGlbSafe1_ZCUD_ADCU11': ['isVehModMngtGlbSafe1Chks_0_Chks', 'isVehModMngtGlbSafe1Cntr_0_Cntr', 'isVehModMngtGlbSafe1EgyLvlElecMai_0', 'isVehModMngtGlbSafe1EgyLvlElecSubtyp_0', 'isVehModMngtGlbSafe1PwrLvlElecMai_0', 'isVehModMngtGlbSafe1PwrLvlElecSubtyp_0', 'isVehModMngtGlbSafe1UsgModSts_0', 'isVehModMngtGlbSafe1CarModSts1_0', 'isVehModMngtGlbSafe1CarModSubtypWdCarModSubtyp_0', 'isVehModMngtGlbSafe1FltEgyCnsWdSts_0'], 'SapaVehMtnSt_ZCUD_ADCU11': ['isSapaVehMtnStVehMtnStChks', 'isSapaVehMtnStVehMtnStCntr', 'isSapaVehMtnStVehMtnSt'], 'ADL3LgtCtrlSts_ZCUD_ADCU11': ['isADL3LgtCtrlStsChks', 'isADL3LgtCtrlStsCntr', 'isADL3LgtCtrlStsDegraded', 'isADL3LgtCtrlStsADMod', 'isADL3LgtCtrlStsQf', 'isADL3LgtCtrlStsSts', 'isADL3LgtCtrlStsCtrlStatus'], 'AsyLatCtrlModReqGroupCfmd_ZCUD_ADCU11': ['isAsyLatCtrlModReqGroupCfmdChks', 'isAsyLatCtrlModReqGroupCfmdCntr', 'isAsyLatCtrlModReqGroupCfmdLatCtrlMod'], 'PrkLatLgtFailr_ZCUD_ADCU11': ['isPrkLatLgtFailrChks', 'isPrkLatLgtFailrCntr', 'isPrkLatLgtFailrPrkLatLgtFailr'], 'DrvrGearShiftDirReq1_EGSM_ADCU11': ['isDrvrGearShiftDirReq1Chks', 'isDrvrGearShiftDirReq1Cntr', 'isDrvrGearShiftDirReq1DwnDwnTipAut', 'isDrvrGearShiftDirReq1DwnTipAut', 'isDrvrGearShiftDirReq1PosnAut', 'isDrvrGearShiftDirReq1UpTipAut', 'isDrvrGearShiftDirReq1UpUpTipAut'], 'DrvrGearShiftDirReq2_EGSM_ADCU11': ['isDrvrGearShiftDirReq2Chks', 'isDrvrGearShiftDirReq2Cntr', 'isDrvrGearShiftDirReq2DwnDwnTipAut', 'isDrvrGearShiftDirReq2DwnTipAut', 'isDrvrGearShiftDirReq2PosnAut', 'isDrvrGearShiftDirReq2UpTipAut', 'isDrvrGearShiftDirReq2UpUpTipAut'], 'DrvrGearShiftParkReq_EGSM_ADCU11': ['isDrvrGearShiftParkReqChks', 'isDrvrGearShiftParkReqCntr', 'isDrvrGearShiftParkReqSts', 'isDrvrGearShiftParkReq1'], 'WhlMotSysSpdActSafe_IEM_ADCU11': ['isWhlMotSysSpdActSafeIsgSpdActSgn800', 'isWhlMotSysSpdActSafeChks', 'isWhlMotSysSpdActSafeCntr', 'isWhlMotSysSpdActSafeQF']}
    sig_group_dataid_dict = {'EngSt1WdSts_XCU_ADCU11': 137, 'VehModMngtGlbSafe1_ZCUD_ADCU11': 116, 'SapaVehMtnSt_ZCUD_ADCU11': 6793, 'ADL3LgtCtrlSts_ZCUD_ADCU11': 883, 'AsyLatCtrlModReqGroupCfmd_ZCUD_ADCU11': 1060, 'PrkLatLgtFailr_ZCUD_ADCU11': 1057, 'DrvrGearShiftDirReq1_EGSM_ADCU11': 57, 'DrvrGearShiftDirReq2_EGSM_ADCU11': 98, 'DrvrGearShiftParkReq_EGSM_ADCU11': 527, 'WhlMotSysSpdActSafe_IEM_ADCU11': 7001}
    e2e_profile_dict = {'EngSt1WdSts_XCU_ADCU11': 'PROFILE_G', 'VehModMngtGlbSafe1_ZCUD_ADCU11': 'PROFILE_G', 'SapaVehMtnSt_ZCUD_ADCU11': 'PROFILE_G', 'ADL3LgtCtrlSts_ZCUD_ADCU11': 'PROFILE_G', 'AsyLatCtrlModReqGroupCfmd_ZCUD_ADCU11': 'PROFILE_G', 'PrkLatLgtFailr_ZCUD_ADCU11': 'PROFILE_G', 'DrvrGearShiftDirReq1_EGSM_ADCU11': 'PROFILE_G', 'DrvrGearShiftDirReq2_EGSM_ADCU11': 'PROFILE_G', 'DrvrGearShiftParkReq_EGSM_ADCU11': 'PROFILE_G', 'WhlMotSysSpdActSafe_IEM_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'EngSt1WdSts_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VehModMngtGlbSafe1_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SapaVehMtnSt_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'ADL3LgtCtrlSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyLatCtrlModReqGroupCfmd_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkLatLgtFailr_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DrvrGearShiftDirReq1_EGSM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DrvrGearShiftDirReq2_EGSM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DrvrGearShiftParkReq_EGSM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'WhlMotSysSpdActSafe_IEM_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isEngSt1WdStsChks:
        startbit = 263
        length = 8
        sig_byteorder = 'Motorola'

    class isEngSt1WdStsCntr:
        startbit = 271
        length = 4
        sig_byteorder = 'Motorola'

    class isEngSt1WdStsEngSt1WdSts:
        startbit = 267
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1Chks_0_Chks:
        startbit = 79
        length = 8
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1Cntr_0_Cntr:
        startbit = 87
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1EgyLvlElecMai_0:
        startbit = 83
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1EgyLvlElecSubtyp_0:
        startbit = 95
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1PwrLvlElecMai_0:
        startbit = 91
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1PwrLvlElecSubtyp_0:
        startbit = 103
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1UsgModSts_0:
        startbit = 99
        length = 4
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1CarModSts1_0:
        startbit = 111
        length = 3
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1CarModSubtypWdCarModSubtyp_0:
        startbit = 108
        length = 3
        sig_byteorder = 'Motorola'

    class isVehModMngtGlbSafe1FltEgyCnsWdSts_0:
        startbit = 105
        length = 1
        sig_byteorder = 'Motorola'

    class isSapaVehMtnStVehMtnStChks:
        startbit = 463
        length = 8
        sig_byteorder = 'Motorola'

    class isSapaVehMtnStVehMtnStCntr:
        startbit = 471
        length = 4
        sig_byteorder = 'Motorola'

    class isSapaVehMtnStVehMtnSt:
        startbit = 467
        length = 3
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsChks:
        startbit = 7
        length = 8
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsCntr:
        startbit = 15
        length = 4
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsDegraded:
        startbit = 11
        length = 4
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsADMod:
        startbit = 23
        length = 2
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsQf:
        startbit = 21
        length = 2
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsSts:
        startbit = 19
        length = 2
        sig_byteorder = 'Motorola'

    class isADL3LgtCtrlStsCtrlStatus:
        startbit = 17
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyLatCtrlModReqGroupCfmdChks:
        startbit = 47
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyLatCtrlModReqGroupCfmdCntr:
        startbit = 55
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyLatCtrlModReqGroupCfmdLatCtrlMod:
        startbit = 51
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkLatLgtFailrChks:
        startbit = 119
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkLatLgtFailrCntr:
        startbit = 127
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkLatLgtFailrPrkLatLgtFailr:
        startbit = 123
        length = 3
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1Chks:
        startbit = 185
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1Cntr:
        startbit = 193
        length = 4
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1DwnDwnTipAut:
        startbit = 205
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1DwnTipAut:
        startbit = 204
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1PosnAut:
        startbit = 203
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1UpTipAut:
        startbit = 202
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq1UpUpTipAut:
        startbit = 201
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2Chks:
        startbit = 200
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2Cntr:
        startbit = 208
        length = 4
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2DwnDwnTipAut:
        startbit = 220
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2DwnTipAut:
        startbit = 219
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2PosnAut:
        startbit = 218
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2UpTipAut:
        startbit = 217
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftDirReq2UpUpTipAut:
        startbit = 216
        length = 1
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftParkReqChks:
        startbit = 231
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftParkReqCntr:
        startbit = 239
        length = 4
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftParkReqSts:
        startbit = 235
        length = 2
        sig_byteorder = 'Motorola'

    class isDrvrGearShiftParkReq1:
        startbit = 233
        length = 1
        sig_byteorder = 'Motorola'

    class isWhlMotSysSpdActSafeIsgSpdActSgn800:
        startbit = 431
        length = 16
        sig_byteorder = 'Motorola'

    class isWhlMotSysSpdActSafeChks:
        startbit = 447
        length = 8
        sig_byteorder = 'Motorola'

    class isWhlMotSysSpdActSafeCntr:
        startbit = 455
        length = 4
        sig_byteorder = 'Motorola'

    class isWhlMotSysSpdActSafeQF:
        startbit = 451
        length = 2
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1ResdFr02:
    msg_name = 'ZcudZCUCANFD1ResdFr02'
    # id=0x139 chn=0 len=64
    sig_group_dict = {'PropulsionResdSig11Safety_XCU_ADCU11': ['isPropulsionResdSig11SafetyUInt16', 'isPropulsionResdSig11SafetyChks', 'isPropulsionResdSig11SafetyCntr'], 'PropulsionResdSig12Safety_XCU_ADCU11': ['isPropulsionResdSig12SafetyCntr', 'isPropulsionResdSig12SafetyChks', 'isPropulsionResdSig12SafetyUInt16'], 'PropulsionResdSig13Safety_XCU_ADCU11': ['isPropulsionResdSig13SafetyUInt16', 'isPropulsionResdSig13SafetyChks', 'isPropulsionResdSig13SafetyCntr'], 'PropulsionResdSig14Safety_XCU_ADCU11': ['isPropulsionResdSig14SafetyCntr', 'isPropulsionResdSig14SafetyChks', 'isPropulsionResdSig14SafetyUInt16'], 'PropulsionResdSig15Safety_XCU_ADCU11': ['isPropulsionResdSig15SafetyUInt16', 'isPropulsionResdSig15SafetyChks', 'isPropulsionResdSig15SafetyCntr'], 'PropulsionResdSig16Safety_XCU_ADCU11': ['isPropulsionResdSig16SafetyCntr', 'isPropulsionResdSig16SafetyChks', 'isPropulsionResdSig16SafetyUInt16'], 'PropulsionResdSig20Safety_XCU_ADCU11': ['isPropulsionResdSig20SafetyCntr', 'isPropulsionResdSig20SafetyChks', 'isPropulsionResdSig20SafetyUInt32']}
    sig_group_dataid_dict = {'PropulsionResdSig11Safety_XCU_ADCU11': 7010, 'PropulsionResdSig12Safety_XCU_ADCU11': 7011, 'PropulsionResdSig13Safety_XCU_ADCU11': 7012, 'PropulsionResdSig14Safety_XCU_ADCU11': 7013, 'PropulsionResdSig15Safety_XCU_ADCU11': 7014, 'PropulsionResdSig16Safety_XCU_ADCU11': 7015, 'PropulsionResdSig20Safety_XCU_ADCU11': 7016}
    e2e_profile_dict = {'PropulsionResdSig11Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig12Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig13Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig14Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig15Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig16Safety_XCU_ADCU11': 'PROFILE_G', 'PropulsionResdSig20Safety_XCU_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'PropulsionResdSig11Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig12Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig13Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig14Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig15Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig16Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PropulsionResdSig20Safety_XCU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isPropulsionResdSig11SafetyUInt16:
        startbit = 279
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig11SafetyChks:
        startbit = 295
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig11SafetyCntr:
        startbit = 303
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig12SafetyCntr:
        startbit = 299
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig12SafetyChks:
        startbit = 311
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig12SafetyUInt16:
        startbit = 319
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig13SafetyUInt16:
        startbit = 335
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig13SafetyChks:
        startbit = 351
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig13SafetyCntr:
        startbit = 359
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig14SafetyCntr:
        startbit = 355
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig14SafetyChks:
        startbit = 367
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig14SafetyUInt16:
        startbit = 375
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig15SafetyUInt16:
        startbit = 391
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig15SafetyChks:
        startbit = 407
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig15SafetyCntr:
        startbit = 415
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig16SafetyCntr:
        startbit = 411
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig16SafetyChks:
        startbit = 423
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig16SafetyUInt16:
        startbit = 431
        length = 16
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig20SafetyCntr:
        startbit = 443
        length = 4
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig20SafetyChks:
        startbit = 455
        length = 8
        sig_byteorder = 'Motorola'

    class isPropulsionResdSig20SafetyUInt32:
        startbit = 463
        length = 32
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr04:
    msg_name = 'AdcuZCUCANFD1Fr04'
    # id=0x109 chn=0 len=64
    sig_group_dict = {'RcwmBrkReq_ADCU1_BCM8': ['isRcwmBrkReqChks', 'isRcwmBrkReqCntr', 'isRcwmBrkReqRcwmBrkReq'], 'RctaBrkReq_ADCU1_BCM8': ['isRctaBrkReqChks', 'isRctaBrkReqCntr', 'isRctaBrkReqRctaBrkReq'], 'AsyALgtSts_ADCU1_ZCUD5': ['isAsyALgtStsChks_0_Chks', 'isAsyALgtStsAsyALgtSts_0', 'isAsyALgtStsCntr_0_Cntr'], 'AsyALgtCtrlMod_ADCU1_ZCUD5': ['isAsyALgtCtrlModChks', 'isAsyALgtCtrlMod1', 'isAsyALgtCtrlModCntr'], 'BrkHptcWarnReqForAutDrv_ADCU1_BCM8': ['isBrkHptcWarnReqForAutDrvChks', 'isBrkHptcWarnReqForAutDrvCntr', 'isBrkHptcWarnReqForAutDrvBrkHptcWarnReqForAutDrv'], 'AD4RWSInhibReq_ADCU1_ZCUD5': ['isAD4RWSInhibReqChks', 'isAD4RWSInhibReqCntr', 'isAD4RWSInhibReqAD4RWSInhibReq'], 'HpaStsFlg_ADCU1_BCM8': ['isHpaStsFlgChks', 'isHpaStsFlgCntr', 'isHpaStsFlgStsFlg'], 'AsyLgtADModeReq_ADCU1_ZCUD5': ['isAsyLgtADModeReqChks', 'isAsyLgtADModeReqCntr', 'isAsyLgtADModeReqADActiveReq', 'isAsyLgtADModeReqADDeactiveReq']}
    sig_group_dataid_dict = {'RcwmBrkReq_ADCU1_BCM8': 6, 'RctaBrkReq_ADCU1_BCM8': 10, 'AsyALgtSts_ADCU1_ZCUD5': 2800, 'AsyALgtCtrlMod_ADCU1_ZCUD5': 3350, 'BrkHptcWarnReqForAutDrv_ADCU1_BCM8': 3367, 'AD4RWSInhibReq_ADCU1_ZCUD5': 3819, 'HpaStsFlg_ADCU1_BCM8': 3810, 'AsyLgtADModeReq_ADCU1_ZCUD5': 3848}
    e2e_profile_dict = {'RcwmBrkReq_ADCU1_BCM8': 'PROFILE_G', 'RctaBrkReq_ADCU1_BCM8': 'PROFILE_G', 'AsyALgtSts_ADCU1_ZCUD5': 'PROFILE_G', 'AsyALgtCtrlMod_ADCU1_ZCUD5': 'PROFILE_G', 'BrkHptcWarnReqForAutDrv_ADCU1_BCM8': 'PROFILE_G', 'AD4RWSInhibReq_ADCU1_ZCUD5': 'PROFILE_G', 'HpaStsFlg_ADCU1_BCM8': 'PROFILE_G', 'AsyLgtADModeReq_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'RcwmBrkReq_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'RctaBrkReq_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyALgtSts_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyALgtCtrlMod_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BrkHptcWarnReqForAutDrv_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AD4RWSInhibReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'HpaStsFlg_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyLgtADModeReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isRcwmBrkReqChks:
        startbit = 415
        length = 8
        sig_byteorder = 'Motorola'

    class isRcwmBrkReqCntr:
        startbit = 423
        length = 4
        sig_byteorder = 'Motorola'

    class isRcwmBrkReqRcwmBrkReq:
        startbit = 419
        length = 1
        sig_byteorder = 'Motorola'

    class isRctaBrkReqChks:
        startbit = 399
        length = 8
        sig_byteorder = 'Motorola'

    class isRctaBrkReqCntr:
        startbit = 407
        length = 4
        sig_byteorder = 'Motorola'

    class isRctaBrkReqRctaBrkReq:
        startbit = 403
        length = 1
        sig_byteorder = 'Motorola'

    class isAsyALgtStsChks_0_Chks:
        startbit = 303
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyALgtStsAsyALgtSts_0:
        startbit = 311
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyALgtStsCntr_0_Cntr:
        startbit = 307
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyALgtCtrlModChks:
        startbit = 287
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyALgtCtrlMod1:
        startbit = 295
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyALgtCtrlModCntr:
        startbit = 291
        length = 4
        sig_byteorder = 'Motorola'

    class isBrkHptcWarnReqForAutDrvChks:
        startbit = 351
        length = 8
        sig_byteorder = 'Motorola'

    class isBrkHptcWarnReqForAutDrvCntr:
        startbit = 359
        length = 4
        sig_byteorder = 'Motorola'

    class isBrkHptcWarnReqForAutDrvBrkHptcWarnReqForAutDrv:
        startbit = 355
        length = 2
        sig_byteorder = 'Motorola'

    class isAD4RWSInhibReqChks:
        startbit = 335
        length = 8
        sig_byteorder = 'Motorola'

    class isAD4RWSInhibReqCntr:
        startbit = 343
        length = 4
        sig_byteorder = 'Motorola'

    class isAD4RWSInhibReqAD4RWSInhibReq:
        startbit = 339
        length = 2
        sig_byteorder = 'Motorola'

    class isHpaStsFlgChks:
        startbit = 367
        length = 8
        sig_byteorder = 'Motorola'

    class isHpaStsFlgCntr:
        startbit = 375
        length = 4
        sig_byteorder = 'Motorola'

    class isHpaStsFlgStsFlg:
        startbit = 371
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyLgtADModeReqChks:
        startbit = 319
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyLgtADModeReqCntr:
        startbit = 327
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyLgtADModeReqADActiveReq:
        startbit = 323
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyLgtADModeReqADDeactiveReq:
        startbit = 321
        length = 1
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr08:
    msg_name = 'AdcuZCUCANFD1Fr08'
    # id=0x71 chn=0 len=64
    sig_group_dict = {'AsyLatCtrlModReqGroup_ADCU1_ZCUD5': ['isAsyLatCtrlModReqGroupChks', 'isAsyLatCtrlModReqGroupAsyLatCtrlModReq', 'isAsyLatCtrlModReqGroupCntr'], 'SftyDecelGroupSafe_ADCU1_BCM8': ['isSftyDecelGroupSafeAsySftyDecelReq', 'isSftyDecelGroupSafeChks', 'isSftyDecelGroupSafeCntr', 'isSftyDecelGroupSafeAsySftyEnaDecel'], 'AsyADL3LgtFuncCtrlSts_ADCU1_BCM8': ['isAsyADL3LgtFuncCtrlStsChks_0_Chks', 'isAsyADL3LgtFuncCtrlStsCntr_0_Cntr', 'isAsyADL3LgtFuncCtrlStsDegraded_0', 'isAsyADL3LgtFuncCtrlStsADMod_0', 'isAsyADL3LgtFuncCtrlStsCtrlSts_0', 'isAsyADL3LgtFuncCtrlStsQf_0', 'isAsyADL3LgtFuncCtrlStsSts_0'], 'MAIAccInhitReq_ADCU1_XCU': ['isMAIAccInhitReqChks', 'isMAIAccInhitReqCntr', 'isMAIAccInhitReqMAIAccInhitReq'], 'PinionSteerAgGroupForBkp_PSCM2b_ADCU11': ['isPinionSteerAgGroupForBkpPinionSteerAgForBkp_1', 'isPinionSteerAgGroupForBkpSteerWhlTqForBkp_1', 'isPinionSteerAgGroupForBkpPinionSteerAgQfForBkp_1', 'isPinionSteerAgGroupForBkpChks_1_Chks', 'isPinionSteerAgGroupForBkpCntr_1_Cntr', 'isPinionSteerAgGroupForBkpPinionSteerAgSpdQfForBkp_1', 'isPinionSteerAgGroupForBkpSteerWhlTqQfForBkp_1', 'isPinionSteerAgGroupForBkpPinionSteerAgSpdForBkp_1'], 'AsyD2DBrkModReq_ADCU1_ZCUD5': ['isAsyD2DBrkModReqChks', 'isAsyD2DBrkModReqCntr', 'isAsyD2DBrkModReqBrkModReq'], 'IMUGyroInf_ADCU1_BCM8': ['isIMUGyroInfImuAcceZ_1', 'isIMUGyroInfImuGyroX_1', 'isIMUGyroInfImuGyroY_1', 'isIMUGyroInfChks_1_Chks', 'isIMUGyroInfCntr_1_Cntr', 'isIMUGyroInfImuStat_1'], 'IMUAccInf_ADCU1_BCM8': ['isIMUAccInfImuAcceX_1', 'isIMUAccInfImuAcceY_1', 'isIMUAccInfImuGyroZ_1', 'isIMUAccInfChks_1_Chks', 'isIMUAccInfCntr_1_Cntr', 'isIMUAccInfImuStat_1']}
    sig_group_dataid_dict = {'AsyLatCtrlModReqGroup_ADCU1_ZCUD5': 7890, 'SftyDecelGroupSafe_ADCU1_BCM8': 76, 'AsyADL3LgtFuncCtrlSts_ADCU1_BCM8': 3814, 'MAIAccInhitReq_ADCU1_XCU': 3811, 'PinionSteerAgGroupForBkp_PSCM2b_ADCU11': 1031, 'AsyD2DBrkModReq_ADCU1_ZCUD5': 3850, 'IMUGyroInf_ADCU1_BCM8': 10548, 'IMUAccInf_ADCU1_BCM8': 10549}
    e2e_profile_dict = {'AsyLatCtrlModReqGroup_ADCU1_ZCUD5': 'PROFILE_G', 'SftyDecelGroupSafe_ADCU1_BCM8': 'PROFILE_G', 'AsyADL3LgtFuncCtrlSts_ADCU1_BCM8': 'PROFILE_G', 'MAIAccInhitReq_ADCU1_XCU': 'PROFILE_G', 'PinionSteerAgGroupForBkp_PSCM2b_ADCU11': 'PROFILE_G', 'AsyD2DBrkModReq_ADCU1_ZCUD5': 'PROFILE_G', 'IMUGyroInf_ADCU1_BCM8': 'PROFILE_G', 'IMUAccInf_ADCU1_BCM8': 'PROFILE_G'}
    e2e_config_dict = {'AsyLatCtrlModReqGroup_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SftyDecelGroupSafe_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyADL3LgtFuncCtrlSts_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'MAIAccInhitReq_ADCU1_XCU': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PinionSteerAgGroupForBkp_PSCM2b_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyD2DBrkModReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'IMUGyroInf_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'IMUAccInf_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAsyLatCtrlModReqGroupChks:
        startbit = 31
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyLatCtrlModReqGroupAsyLatCtrlModReq:
        startbit = 39
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyLatCtrlModReqGroupCntr:
        startbit = 35
        length = 4
        sig_byteorder = 'Motorola'

    class isSftyDecelGroupSafeAsySftyDecelReq:
        startbit = 191
        length = 8
        sig_byteorder = 'Motorola'

    class isSftyDecelGroupSafeChks:
        startbit = 199
        length = 8
        sig_byteorder = 'Motorola'

    class isSftyDecelGroupSafeCntr:
        startbit = 207
        length = 4
        sig_byteorder = 'Motorola'

    class isSftyDecelGroupSafeAsySftyEnaDecel:
        startbit = 203
        length = 1
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsChks_0_Chks:
        startbit = 215
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsCntr_0_Cntr:
        startbit = 223
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsDegraded_0:
        startbit = 219
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsADMod_0:
        startbit = 231
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsCtrlSts_0:
        startbit = 229
        length = 1
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsQf_0:
        startbit = 228
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADL3LgtFuncCtrlStsSts_0:
        startbit = 226
        length = 2
        sig_byteorder = 'Motorola'

    class isMAIAccInhitReqChks:
        startbit = 63
        length = 8
        sig_byteorder = 'Motorola'

    class isMAIAccInhitReqCntr:
        startbit = 71
        length = 4
        sig_byteorder = 'Motorola'

    class isMAIAccInhitReqMAIAccInhitReq:
        startbit = 67
        length = 1
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpPinionSteerAgForBkp_1:
        startbit = 79
        length = 15
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpSteerWhlTqForBkp_1:
        startbit = 95
        length = 14
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpPinionSteerAgQfForBkp_1:
        startbit = 97
        length = 2
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpChks_1_Chks:
        startbit = 111
        length = 8
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpCntr_1_Cntr:
        startbit = 119
        length = 4
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpPinionSteerAgSpdQfForBkp_1:
        startbit = 115
        length = 2
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpSteerWhlTqQfForBkp_1:
        startbit = 113
        length = 2
        sig_byteorder = 'Motorola'

    class isPinionSteerAgGroupForBkpPinionSteerAgSpdForBkp_1:
        startbit = 127
        length = 14
        sig_byteorder = 'Motorola'

    class isAsyD2DBrkModReqChks:
        startbit = 15
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyD2DBrkModReqCntr:
        startbit = 23
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyD2DBrkModReqBrkModReq:
        startbit = 19
        length = 2
        sig_byteorder = 'Motorola'

    class isIMUGyroInfImuAcceZ_1:
        startbit = 343
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUGyroInfImuGyroX_1:
        startbit = 359
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUGyroInfImuGyroY_1:
        startbit = 375
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUGyroInfChks_1_Chks:
        startbit = 391
        length = 8
        sig_byteorder = 'Motorola'

    class isIMUGyroInfCntr_1_Cntr:
        startbit = 399
        length = 4
        sig_byteorder = 'Motorola'

    class isIMUGyroInfImuStat_1:
        startbit = 395
        length = 2
        sig_byteorder = 'Motorola'

    class isIMUAccInfImuAcceX_1:
        startbit = 279
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUAccInfImuAcceY_1:
        startbit = 295
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUAccInfImuGyroZ_1:
        startbit = 311
        length = 16
        sig_byteorder = 'Motorola'

    class isIMUAccInfChks_1_Chks:
        startbit = 327
        length = 8
        sig_byteorder = 'Motorola'

    class isIMUAccInfCntr_1_Cntr:
        startbit = 335
        length = 4
        sig_byteorder = 'Motorola'

    class isIMUAccInfImuStat_1:
        startbit = 331
        length = 2
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr23:
    msg_name = 'AdcuZCUCANFD1Fr23'
    # id=0x116 chn=0 len=64
    sig_group_dict = {'SteerTqAddlForEma_ADCU1_ZCUD5': ['isSteerTqAddlForEmaSteerTqAddlForEma', 'isSteerTqAddlForEmaChks', 'isSteerTqAddlForEmaCntr'], 'AsySftyEnaDecelByDBS_ADCU1_BCM8': ['isAsySftyEnaDecelByDBSChks', 'isAsySftyEnaDecelByDBSCntr', 'isAsySftyEnaDecelByDBSAsySftyEnaDecelByDBS'], 'AsySVCtrlReqGroup_ADCU1_ZCUD5': ['isAsySVCtrlReqGroupDstReq', 'isAsySVCtrlReqGroupSmoothCtrlMod', 'isAsySVCtrlReqGroupGearCtrlReq', 'isAsySVCtrlReqGroupSpdReq', 'isAsySVCtrlReqGroupChks', 'isAsySVCtrlReqGroupCntr'], 'TorWarningReq_ADCU1_DHU1': ['isTorWarningReqChks', 'isTorWarningReqCntr', 'isTorWarningReqAsySafestopsts']}
    sig_group_dataid_dict = {'SteerTqAddlForEma_ADCU1_ZCUD5': 3110, 'AsySftyEnaDecelByDBS_ADCU1_BCM8': 668, 'AsySVCtrlReqGroup_ADCU1_ZCUD5': 3853, 'TorWarningReq_ADCU1_DHU1': 3862}
    e2e_profile_dict = {'SteerTqAddlForEma_ADCU1_ZCUD5': 'PROFILE_G', 'AsySftyEnaDecelByDBS_ADCU1_BCM8': 'PROFILE_G', 'AsySVCtrlReqGroup_ADCU1_ZCUD5': 'PROFILE_G', 'TorWarningReq_ADCU1_DHU1': 'PROFILE_G'}
    e2e_config_dict = {'SteerTqAddlForEma_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsySftyEnaDecelByDBS_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsySVCtrlReqGroup_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'TorWarningReq_ADCU1_DHU1': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isSteerTqAddlForEmaSteerTqAddlForEma:
        startbit = 453
        length = 14
        sig_byteorder = 'Motorola'

    class isSteerTqAddlForEmaChks:
        startbit = 471
        length = 8
        sig_byteorder = 'Motorola'

    class isSteerTqAddlForEmaCntr:
        startbit = 479
        length = 4
        sig_byteorder = 'Motorola'

    class isAsySftyEnaDecelByDBSChks:
        startbit = 375
        length = 8
        sig_byteorder = 'Motorola'

    class isAsySftyEnaDecelByDBSCntr:
        startbit = 383
        length = 4
        sig_byteorder = 'Motorola'

    class isAsySftyEnaDecelByDBSAsySftyEnaDecelByDBS:
        startbit = 379
        length = 1
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupDstReq:
        startbit = 391
        length = 15
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupSmoothCtrlMod:
        startbit = 392
        length = 1
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupGearCtrlReq:
        startbit = 407
        length = 3
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupSpdReq:
        startbit = 404
        length = 13
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupChks:
        startbit = 423
        length = 8
        sig_byteorder = 'Motorola'

    class isAsySVCtrlReqGroupCntr:
        startbit = 431
        length = 4
        sig_byteorder = 'Motorola'

    class isTorWarningReqChks:
        startbit = 439
        length = 8
        sig_byteorder = 'Motorola'

    class isTorWarningReqCntr:
        startbit = 447
        length = 4
        sig_byteorder = 'Motorola'

    class isTorWarningReqAsySafestopsts:
        startbit = 443
        length = 1
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr05:
    msg_name = 'AdcuZCUCANFD1Fr05'
    # id=0x480 chn=0 len=64
    sig_group_dict = {'AsyPinionAgReqSafe_ADCU1_PSCM1a': ['isAsyPinionAgReqSafeAsyPinionAgReq_0', 'isAsyPinionAgReqSafeAsyPinionAgReqChks_0_Chks', 'isAsyPinionAgReqSafeAsyPinionAgReqCntr_0_Cntr']}
    sig_group_dataid_dict = {'AsyPinionAgReqSafe_ADCU1_PSCM1a': 759}
    e2e_profile_dict = {'AsyPinionAgReqSafe_ADCU1_PSCM1a': 'PROFILE_G'}
    e2e_config_dict = {'AsyPinionAgReqSafe_ADCU1_PSCM1a': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAsyPinionAgReqSafeAsyPinionAgReq_0:
        startbit = 159
        length = 15
        sig_byteorder = 'Motorola'

    class isAsyPinionAgReqSafeAsyPinionAgReqChks_0_Chks:
        startbit = 175
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyPinionAgReqSafeAsyPinionAgReqCntr_0_Cntr:
        startbit = 183
        length = 4
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr13:
    msg_name = 'AdcuZCUCANFD1Fr13'
    # id=0x190 chn=0 len=64
    sig_group_dict = {'PreCrashFrontData_ADCU1_SRS3': ['isPreCrashFrontDataChks', 'isPreCrashFrontDataClosingVelocity', 'isPreCrashFrontDataOverLap', 'isPreCrashFrontDataTimeToImpact', 'isPreCrashFrontDataCntr', 'isPreCrashFrontDataObjectClass'], 'AsyADL3FuncCtrlSts_ADCU1_ZCUD5': ['isAsyADL3FuncCtrlStsChks_0_Chks', 'isAsyADL3FuncCtrlStsCntr_0_Cntr', 'isAsyADL3FuncCtrlStsDegraded_0', 'isAsyADL3FuncCtrlStsADMod_0', 'isAsyADL3FuncCtrlStsQf_0', 'isAsyADL3FuncCtrlStsSts_0', 'isAsyADL3FuncCtrlStsCtrlSts_0'], 'AsyADModeReq_ADCU1_ZCUD5': ['isAsyADModeReqChks_0_Chks', 'isAsyADModeReqCntr_0_Cntr', 'isAsyADModeReqADActiveReq_0', 'isAsyADModeReqADDeactiveReq_0']}
    sig_group_dataid_dict = {'PreCrashFrontData_ADCU1_SRS3': 1041, 'AsyADL3FuncCtrlSts_ADCU1_ZCUD5': 3351, 'AsyADModeReq_ADCU1_ZCUD5': 3352}
    e2e_profile_dict = {'PreCrashFrontData_ADCU1_SRS3': 'PROFILE_G', 'AsyADL3FuncCtrlSts_ADCU1_ZCUD5': 'PROFILE_G', 'AsyADModeReq_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'PreCrashFrontData_ADCU1_SRS3': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyADL3FuncCtrlSts_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyADModeReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isPreCrashFrontDataChks:
        startbit = 191
        length = 8
        sig_byteorder = 'Motorola'

    class isPreCrashFrontDataClosingVelocity:
        startbit = 199
        length = 8
        sig_byteorder = 'Motorola'

    class isPreCrashFrontDataOverLap:
        startbit = 207
        length = 8
        sig_byteorder = 'Motorola'

    class isPreCrashFrontDataTimeToImpact:
        startbit = 215
        length = 8
        sig_byteorder = 'Motorola'

    class isPreCrashFrontDataCntr:
        startbit = 223
        length = 4
        sig_byteorder = 'Motorola'

    class isPreCrashFrontDataObjectClass:
        startbit = 219
        length = 3
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsChks_0_Chks:
        startbit = 263
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsCntr_0_Cntr:
        startbit = 271
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsDegraded_0:
        startbit = 267
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsADMod_0:
        startbit = 279
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsQf_0:
        startbit = 277
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsSts_0:
        startbit = 275
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADL3FuncCtrlStsCtrlSts_0:
        startbit = 273
        length = 1
        sig_byteorder = 'Motorola'

    class isAsyADModeReqChks_0_Chks:
        startbit = 311
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyADModeReqCntr_0_Cntr:
        startbit = 319
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyADModeReqADActiveReq_0:
        startbit = 315
        length = 2
        sig_byteorder = 'Motorola'

    class isAsyADModeReqADDeactiveReq_0:
        startbit = 313
        length = 1
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr22:
    msg_name = 'AdcuZCUCANFD1Fr22'
    # id=0x1CA chn=0 len=64
    sig_group_dict = {'ADCtrlMode_ADCU1_DHU1': ['isADCtrlModeChks', 'isADCtrlModeCntr', 'isADCtrlModeADCtrlMode'], 'AD4WhlLockReq_ADCU1_ZCUD5': ['isAD4WhlLockReqChks', 'isAD4WhlLockReqCntr', 'isAD4WhlLockReqWhlLockReq']}
    sig_group_dataid_dict = {'ADCtrlMode_ADCU1_DHU1': 3739, 'AD4WhlLockReq_ADCU1_ZCUD5': 4342}
    e2e_profile_dict = {'ADCtrlMode_ADCU1_DHU1': 'PROFILE_G', 'AD4WhlLockReq_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'ADCtrlMode_ADCU1_DHU1': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AD4WhlLockReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isADCtrlModeChks:
        startbit = 31
        length = 8
        sig_byteorder = 'Motorola'

    class isADCtrlModeCntr:
        startbit = 39
        length = 4
        sig_byteorder = 'Motorola'

    class isADCtrlModeADCtrlMode:
        startbit = 35
        length = 2
        sig_byteorder = 'Motorola'

    class isAD4WhlLockReqChks:
        startbit = 15
        length = 8
        sig_byteorder = 'Motorola'

    class isAD4WhlLockReqCntr:
        startbit = 23
        length = 4
        sig_byteorder = 'Motorola'

    class isAD4WhlLockReqWhlLockReq:
        startbit = 19
        length = 2
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1ResdFr01:
    msg_name = 'AdcuZCUCANFD1ResdFr01'
    # id=0x137 chn=0 len=64
    sig_group_dict = {'ActvSafetyResdSig12Safety_ADCU1_BCM8': ['isActvSafetyResdSig12SafetyUInt16', 'isActvSafetyResdSig12SafetyChks', 'isActvSafetyResdSig12SafetyCntr'], 'ActvSafetyResdSig13Safety_ADCU1_BCM8': ['isActvSafetyResdSig13SafetyCntr', 'isActvSafetyResdSig13SafetyChks', 'isActvSafetyResdSig13SafetyUInt16'], 'ActvSafetyResdSig14Safety_ADCU1_BCM8': ['isActvSafetyResdSig14SafetyUInt16', 'isActvSafetyResdSig14SafetyChks', 'isActvSafetyResdSig14SafetyCntr'], 'ActvSafetyResdSig15Safety_ADCU1_BCM8': ['isActvSafetyResdSig15SafetyCntr', 'isActvSafetyResdSig15SafetyChks', 'isActvSafetyResdSig15SafetyUInt16'], 'ActvSafetyResdSig19Safety_ADCU1_BCM8': ['isActvSafetyResdSig19SafetyCntr', 'isActvSafetyResdSig19SafetyChks', 'isActvSafetyResdSig19SafetyUInt32']}
    sig_group_dataid_dict = {'ActvSafetyResdSig12Safety_ADCU1_BCM8': 3801, 'ActvSafetyResdSig13Safety_ADCU1_BCM8': 3802, 'ActvSafetyResdSig14Safety_ADCU1_BCM8': 3803, 'ActvSafetyResdSig15Safety_ADCU1_BCM8': 3804, 'ActvSafetyResdSig19Safety_ADCU1_BCM8': 3805}
    e2e_profile_dict = {'ActvSafetyResdSig12Safety_ADCU1_BCM8': 'PROFILE_G', 'ActvSafetyResdSig13Safety_ADCU1_BCM8': 'PROFILE_G', 'ActvSafetyResdSig14Safety_ADCU1_BCM8': 'PROFILE_G', 'ActvSafetyResdSig15Safety_ADCU1_BCM8': 'PROFILE_G', 'ActvSafetyResdSig19Safety_ADCU1_BCM8': 'PROFILE_G'}
    e2e_config_dict = {'ActvSafetyResdSig12Safety_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'ActvSafetyResdSig13Safety_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'ActvSafetyResdSig14Safety_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'ActvSafetyResdSig15Safety_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'ActvSafetyResdSig19Safety_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isActvSafetyResdSig12SafetyUInt16:
        startbit = 359
        length = 16
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig12SafetyChks:
        startbit = 375
        length = 8
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig12SafetyCntr:
        startbit = 383
        length = 4
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig13SafetyCntr:
        startbit = 379
        length = 4
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig13SafetyChks:
        startbit = 391
        length = 8
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig13SafetyUInt16:
        startbit = 399
        length = 16
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig14SafetyUInt16:
        startbit = 415
        length = 16
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig14SafetyChks:
        startbit = 431
        length = 8
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig14SafetyCntr:
        startbit = 439
        length = 4
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig15SafetyCntr:
        startbit = 435
        length = 4
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig15SafetyChks:
        startbit = 447
        length = 8
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig15SafetyUInt16:
        startbit = 455
        length = 16
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig19SafetyCntr:
        startbit = 467
        length = 4
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig19SafetyChks:
        startbit = 479
        length = 8
        sig_byteorder = 'Motorola'

    class isActvSafetyResdSig19SafetyUInt32:
        startbit = 487
        length = 32
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr07:
    msg_name = 'AdcuZCUCANFD1Fr07'
    # id=0x280 chn=0 len=64
    sig_group_dict = {'AESCtrlReq_ADCU1_ZCUD5': ['isAESCtrlReqAESCtrlReq_0', 'isAESCtrlReqCntr_0_Cntr', 'isAESCtrlReqChks_0_Chks']}
    sig_group_dataid_dict = {'AESCtrlReq_ADCU1_ZCUD5': 3851}
    e2e_profile_dict = {'AESCtrlReq_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'AESCtrlReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAESCtrlReqAESCtrlReq_0:
        startbit = 173
        length = 2
        sig_byteorder = 'Motorola'

    class isAESCtrlReqCntr_0_Cntr:
        startbit = 171
        length = 4
        sig_byteorder = 'Motorola'

    class isAESCtrlReqChks_0_Chks:
        startbit = 183
        length = 8
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr02:
    msg_name = 'AdcuZCUCANFD1Fr02'
    # id=0x1F0 chn=0 len=64
    sig_group_dict = {'AD4DrvOffReqForLgtCtrl_ADCU1_ZCUD5': ['isAD4DrvOffReqForLgtCtrlChks', 'isAD4DrvOffReqForLgtCtrlCntr', 'isAD4DrvOffReqForLgtCtrlDrvOffReq'], 'AD4AsyStandStillReq_ADCU1_ZCUD5': ['isAD4AsyStandStillReqChks', 'isAD4AsyStandStillReqCntr', 'isAD4AsyStandStillReqStandStillReq'], 'AsyALgtReqRngForSafe_ADCU1_ZCUD5': ['isAsyALgtReqRngForSafeChks_0_Chks', 'isAsyALgtReqRngForSafeCntr_0_Cntr', 'isAsyALgtReqRngForSafeMax_0', 'isAsyALgtReqRngForSafeMin_0']}
    sig_group_dataid_dict = {'AD4DrvOffReqForLgtCtrl_ADCU1_ZCUD5': 4379, 'AD4AsyStandStillReq_ADCU1_ZCUD5': 4374, 'AsyALgtReqRngForSafe_ADCU1_ZCUD5': 3361}
    e2e_profile_dict = {'AD4DrvOffReqForLgtCtrl_ADCU1_ZCUD5': 'PROFILE_G', 'AD4AsyStandStillReq_ADCU1_ZCUD5': 'PROFILE_G', 'AsyALgtReqRngForSafe_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'AD4DrvOffReqForLgtCtrl_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AD4AsyStandStillReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'AsyALgtReqRngForSafe_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAD4DrvOffReqForLgtCtrlChks:
        startbit = 503
        length = 8
        sig_byteorder = 'Motorola'

    class isAD4DrvOffReqForLgtCtrlCntr:
        startbit = 511
        length = 4
        sig_byteorder = 'Motorola'

    class isAD4DrvOffReqForLgtCtrlDrvOffReq:
        startbit = 507
        length = 1
        sig_byteorder = 'Motorola'

    class isAD4AsyStandStillReqChks:
        startbit = 487
        length = 8
        sig_byteorder = 'Motorola'

    class isAD4AsyStandStillReqCntr:
        startbit = 495
        length = 4
        sig_byteorder = 'Motorola'

    class isAD4AsyStandStillReqStandStillReq:
        startbit = 491
        length = 1
        sig_byteorder = 'Motorola'

    class isAsyALgtReqRngForSafeChks_0_Chks:
        startbit = 447
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyALgtReqRngForSafeCntr_0_Cntr:
        startbit = 455
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyALgtReqRngForSafeMax_0:
        startbit = 451
        length = 12
        sig_byteorder = 'Motorola'

    class isAsyALgtReqRngForSafeMin_0:
        startbit = 471
        length = 12
        sig_byteorder = 'Motorola'

class PASZCUCANFD1Fr15:
    msg_name = 'PASZCUCANFD1Fr15'
    # id=0x24B chn=0 len=64
    sig_group_dict = {'MobDevRPAAuthentReq1_ADCU1_TCAM4': ['isMobDevRPAAuthentReq1AuthentSts', 'isMobDevRPAAuthentReq1Cntr', 'isMobDevRPAAuthentReq1Chks', 'isMobDevRPAAuthentReq1RndX', 'isMobDevRPAAuthentReq1RndY'], 'PrkgPinionAgReqGroup_ADCU1_PSCM1a': ['isPrkgPinionAgReqGroupParkAssiPinionAgReq_1', 'isPrkgPinionAgReqGroupParkAssiPinionAgReqChks_1_Chks', 'isPrkgPinionAgReqGroupParkAssiPinionAgReqCntr_1_Cntr', 'isPrkgPinionAgReqGroupQF_1']}
    sig_group_dataid_dict = {'MobDevRPAAuthentReq1_ADCU1_TCAM4': 3544, 'PrkgPinionAgReqGroup_ADCU1_PSCM1a': 433}
    e2e_profile_dict = {'MobDevRPAAuthentReq1_ADCU1_TCAM4': 'PROFILE_G', 'PrkgPinionAgReqGroup_ADCU1_PSCM1a': 'PROFILE_G'}
    e2e_config_dict = {'MobDevRPAAuthentReq1_ADCU1_TCAM4': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgPinionAgReqGroup_ADCU1_PSCM1a': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isMobDevRPAAuthentReq1AuthentSts:
        startbit = 214
        length = 3
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthentReq1Cntr:
        startbit = 211
        length = 4
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthentReq1Chks:
        startbit = 223
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthentReq1RndX:
        startbit = 231
        length = 8
        sig_byteorder = 'Motorola'

    class isMobDevRPAAuthentReq1RndY:
        startbit = 239
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgPinionAgReqGroupParkAssiPinionAgReq_1:
        startbit = 310
        length = 15
        sig_byteorder = 'Motorola'

    class isPrkgPinionAgReqGroupParkAssiPinionAgReqChks_1_Chks:
        startbit = 327
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgPinionAgReqGroupParkAssiPinionAgReqCntr_1_Cntr:
        startbit = 335
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgPinionAgReqGroupQF_1:
        startbit = 331
        length = 2
        sig_byteorder = 'Motorola'

class PASZCUCANFD1Fr07:
    msg_name = 'PASZCUCANFD1Fr07'
    # id=0x60 chn=0 len=64
    sig_group_dict = {'GearPrkgAssiReqGroup_ADCU1_ZCUD5': ['isGearPrkgAssiReqGroupChks', 'isGearPrkgAssiReqGroupCntr', 'isGearPrkgAssiReqGroupGearPrkgAssiReq1'], 'PrkgAssiElectcStabyProgCtrlModReqGroup_ADCU1_ASDM4': ['isPrkgAssiElectcStabyProgCtrlModReqGroupChks', 'isPrkgAssiElectcStabyProgCtrlModReqGroupCntr', 'isPrkgAssiElectcStabyProgCtrlModReqGroupPASElectcStabyProgCtrlModReq'], 'PrkgSpdCtrlSafeGroup_ADCU1_ZCUD5': ['isPrkgSpdCtrlSafeGroupChks', 'isPrkgSpdCtrlSafeGroupPrkgAssiALowrLim', 'isPrkgSpdCtrlSafeGroupPrkgAssiAReq1', 'isPrkgSpdCtrlSafeGroupPrkgAssiAUpprLim', 'isPrkgSpdCtrlSafeGroupPrkgAssiALowrSlop', 'isPrkgSpdCtrlSafeGroupPrkgAssiAUpprSlop', 'isPrkgSpdCtrlSafeGroupCntr', 'isPrkgSpdCtrlSafeGroupDrvrAsscSysBrkFctMod'], 'PrkgSpdCtrlSafeGroupHPA_ADCU1_ZCUD5': ['isPrkgSpdCtrlSafeGroupHPACntr', 'isPrkgSpdCtrlSafeGroupHPAPrkgAssiALowrLim', 'isPrkgSpdCtrlSafeGroupHPAPrkgAssiAReq', 'isPrkgSpdCtrlSafeGroupHPADrvrAsscSysBrkFctMod', 'isPrkgSpdCtrlSafeGroupHPAChks', 'isPrkgSpdCtrlSafeGroupHPAPrkgAssiALowrSlop', 'isPrkgSpdCtrlSafeGroupHPAPrkgAssiAUpprSlop', 'isPrkgSpdCtrlSafeGroupHPAPrkgAssiAUpprLim'], 'GearSapaToBrkReq_ADCU1_ZCUD5': ['isGearSapaToBrkReqChks', 'isGearSapaToBrkReqCntr', 'isGearSapaToBrkReqGearPrkgAssiReq1'], 'SapaDst_ADCU1_ZCUD5': ['isSapaDstSapaDst', 'isSapaDstChks', 'isSapaDstCntr'], 'SapaMod_ADCU1_ZCUD5': ['isSapaModCntr', 'isSapaModChks', 'isSapaModSapaMod'], 'PrkgAgReReqGroup_ADCU1_ZCUD5': ['isPrkgAgReReqGroupPrkgAgReReq', 'isPrkgAgReReqGroupChks', 'isPrkgAgReReqGroupCntr'], 'PrkgSpdCtrlSafeGroup1_ADCU1_ZCUD5': ['isPrkgSpdCtrlSafeGroup1PrkgAssiALowrLim', 'isPrkgSpdCtrlSafeGroup1PrkgAssiAReq', 'isPrkgSpdCtrlSafeGroup1DrvrAsscSysBrkFctMod', 'isPrkgSpdCtrlSafeGroup1PrkgAssiAUpprLim', 'isPrkgSpdCtrlSafeGroup1Chks', 'isPrkgSpdCtrlSafeGroup1PrkgAssiALowrSlop', 'isPrkgSpdCtrlSafeGroup1PrkgAssiAUpprSlop', 'isPrkgSpdCtrlSafeGroup1Cntr'], 'DPACtrlModReq_ADCU1_ZCUD5': ['isDPACtrlModReqChks_1_Chks', 'isDPACtrlModReqCntr_1_Cntr', 'isDPACtrlModReqDPACtrlModReq_1'], 'DPAAgReqGroup_ADCU1_ZCUD8': ['isDPAAgReqGroupRtonAgReq', 'isDPAAgReqGroupTrgtAg', 'isDPAAgReqGroupVehAtaRtonlAg', 'isDPAAgReqGroupChks', 'isDPAAgReqGroupCntr']}
    sig_group_dataid_dict = {'GearPrkgAssiReqGroup_ADCU1_ZCUD5': 2, 'PrkgAssiElectcStabyProgCtrlModReqGroup_ADCU1_ASDM4': 455, 'PrkgSpdCtrlSafeGroup_ADCU1_ZCUD5': 60, 'PrkgSpdCtrlSafeGroupHPA_ADCU1_ZCUD5': 3816, 'GearSapaToBrkReq_ADCU1_ZCUD5': 3820, 'SapaDst_ADCU1_ZCUD5': 3821, 'SapaMod_ADCU1_ZCUD5': 3822, 'PrkgAgReReqGroup_ADCU1_ZCUD5': 3854, 'PrkgSpdCtrlSafeGroup1_ADCU1_ZCUD5': 3859, 'DPACtrlModReq_ADCU1_ZCUD5': 3817, 'DPAAgReqGroup_ADCU1_ZCUD8': 3818}
    e2e_profile_dict = {'GearPrkgAssiReqGroup_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgAssiElectcStabyProgCtrlModReqGroup_ADCU1_ASDM4': 'PROFILE_G', 'PrkgSpdCtrlSafeGroup_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgSpdCtrlSafeGroupHPA_ADCU1_ZCUD5': 'PROFILE_G', 'GearSapaToBrkReq_ADCU1_ZCUD5': 'PROFILE_G', 'SapaDst_ADCU1_ZCUD5': 'PROFILE_G', 'SapaMod_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgAgReReqGroup_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgSpdCtrlSafeGroup1_ADCU1_ZCUD5': 'PROFILE_G', 'DPACtrlModReq_ADCU1_ZCUD5': 'PROFILE_G', 'DPAAgReqGroup_ADCU1_ZCUD8': 'PROFILE_G'}
    e2e_config_dict = {'GearPrkgAssiReqGroup_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgAssiElectcStabyProgCtrlModReqGroup_ADCU1_ASDM4': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgSpdCtrlSafeGroup_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgSpdCtrlSafeGroupHPA_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'GearSapaToBrkReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SapaDst_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SapaMod_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgAgReReqGroup_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgSpdCtrlSafeGroup1_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DPACtrlModReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DPAAgReqGroup_ADCU1_ZCUD8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isGearPrkgAssiReqGroupChks:
        startbit = 7
        length = 8
        sig_byteorder = 'Motorola'

    class isGearPrkgAssiReqGroupCntr:
        startbit = 15
        length = 4
        sig_byteorder = 'Motorola'

    class isGearPrkgAssiReqGroupGearPrkgAssiReq1:
        startbit = 11
        length = 2
        sig_byteorder = 'Motorola'

    class isPrkgAssiElectcStabyProgCtrlModReqGroupChks:
        startbit = 71
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgAssiElectcStabyProgCtrlModReqGroupCntr:
        startbit = 79
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgAssiElectcStabyProgCtrlModReqGroupPASElectcStabyProgCtrlModReq:
        startbit = 75
        length = 3
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupChks:
        startbit = 87
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupPrkgAssiALowrLim:
        startbit = 95
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupPrkgAssiAReq1:
        startbit = 103
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupPrkgAssiAUpprLim:
        startbit = 111
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupPrkgAssiALowrSlop:
        startbit = 119
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupPrkgAssiAUpprSlop:
        startbit = 112
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupCntr:
        startbit = 121
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupDrvrAsscSysBrkFctMod:
        startbit = 133
        length = 2
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPACntr:
        startbit = 195
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAPrkgAssiALowrLim:
        startbit = 207
        length = 11
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAPrkgAssiAReq:
        startbit = 212
        length = 11
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPADrvrAsscSysBrkFctMod:
        startbit = 217
        length = 2
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAChks:
        startbit = 231
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAPrkgAssiALowrSlop:
        startbit = 239
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAPrkgAssiAUpprSlop:
        startbit = 247
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroupHPAPrkgAssiAUpprLim:
        startbit = 255
        length = 11
        sig_byteorder = 'Motorola'

    class isGearSapaToBrkReqChks:
        startbit = 23
        length = 8
        sig_byteorder = 'Motorola'

    class isGearSapaToBrkReqCntr:
        startbit = 31
        length = 4
        sig_byteorder = 'Motorola'

    class isGearSapaToBrkReqGearPrkgAssiReq1:
        startbit = 27
        length = 2
        sig_byteorder = 'Motorola'

    class isSapaDstSapaDst:
        startbit = 260
        length = 13
        sig_byteorder = 'Motorola'

    class isSapaDstChks:
        startbit = 279
        length = 8
        sig_byteorder = 'Motorola'

    class isSapaDstCntr:
        startbit = 287
        length = 4
        sig_byteorder = 'Motorola'

    class isSapaModCntr:
        startbit = 283
        length = 4
        sig_byteorder = 'Motorola'

    class isSapaModChks:
        startbit = 295
        length = 8
        sig_byteorder = 'Motorola'

    class isSapaModSapaMod:
        startbit = 303
        length = 1
        sig_byteorder = 'Motorola'

    class isPrkgAgReReqGroupPrkgAgReReq:
        startbit = 39
        length = 15
        sig_byteorder = 'Motorola'

    class isPrkgAgReReqGroupChks:
        startbit = 40
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgAgReReqGroupCntr:
        startbit = 48
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1PrkgAssiALowrLim:
        startbit = 130
        length = 11
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1PrkgAssiAReq:
        startbit = 151
        length = 11
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1DrvrAsscSysBrkFctMod:
        startbit = 156
        length = 2
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1PrkgAssiAUpprLim:
        startbit = 154
        length = 11
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1Chks:
        startbit = 175
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1PrkgAssiALowrSlop:
        startbit = 183
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1PrkgAssiAUpprSlop:
        startbit = 191
        length = 7
        sig_byteorder = 'Motorola'

    class isPrkgSpdCtrlSafeGroup1Cntr:
        startbit = 199
        length = 4
        sig_byteorder = 'Motorola'

    class isDPACtrlModReqChks_1_Chks:
        startbit = 351
        length = 8
        sig_byteorder = 'Motorola'

    class isDPACtrlModReqCntr_1_Cntr:
        startbit = 359
        length = 4
        sig_byteorder = 'Motorola'

    class isDPACtrlModReqDPACtrlModReq_1:
        startbit = 355
        length = 4
        sig_byteorder = 'Motorola'

    class isDPAAgReqGroupRtonAgReq:
        startbit = 423
        length = 12
        sig_byteorder = 'Motorola'

    class isDPAAgReqGroupTrgtAg:
        startbit = 427
        length = 12
        sig_byteorder = 'Motorola'

    class isDPAAgReqGroupVehAtaRtonlAg:
        startbit = 447
        length = 12
        sig_byteorder = 'Motorola'

    class isDPAAgReqGroupChks:
        startbit = 451
        length = 8
        sig_byteorder = 'Motorola'

    class isDPAAgReqGroupCntr:
        startbit = 459
        length = 4
        sig_byteorder = 'Motorola'

class PASZCUCANFD1Fr20:
    msg_name = 'PASZCUCANFD1Fr20'
    # id=0x112 chn=0 len=64
    sig_group_dict = {'PrkgBrkElectcCtrlReq_ADCU1_ZCUD5': ['isPrkgBrkElectcCtrlReqChks', 'isPrkgBrkElectcCtrlReqCntr', 'isPrkgBrkElectcCtrlReqReq'], 'PrkgStandstillReq_ADCU1_ZCUD5': ['isPrkgStandstillReqChks', 'isPrkgStandstillReqCntr', 'isPrkgStandstillReqReqSts1'], 'PrkgAccrOvrdnCtrlReqgrp_ADCU1_ZCUD5': ['isPrkgAccrOvrdnCtrlReqgrpChks', 'isPrkgAccrOvrdnCtrlReqgrpCntr', 'isPrkgAccrOvrdnCtrlReqgrpPrkgAccrOvrdnCtrlReq'], 'SteerReInhibReq_ADCU1_ZCUD5': ['isSteerReInhibReqChks', 'isSteerReInhibReqCntr', 'isSteerReInhibReqAD4RWSInhibReq']}
    sig_group_dataid_dict = {'PrkgBrkElectcCtrlReq_ADCU1_ZCUD5': 555, 'PrkgStandstillReq_ADCU1_ZCUD5': 451, 'PrkgAccrOvrdnCtrlReqgrp_ADCU1_ZCUD5': 3742, 'SteerReInhibReq_ADCU1_ZCUD5': 3823}
    e2e_profile_dict = {'PrkgBrkElectcCtrlReq_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgStandstillReq_ADCU1_ZCUD5': 'PROFILE_G', 'PrkgAccrOvrdnCtrlReqgrp_ADCU1_ZCUD5': 'PROFILE_G', 'SteerReInhibReq_ADCU1_ZCUD5': 'PROFILE_G'}
    e2e_config_dict = {'PrkgBrkElectcCtrlReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgStandstillReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PrkgAccrOvrdnCtrlReqgrp_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'SteerReInhibReq_ADCU1_ZCUD5': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isPrkgBrkElectcCtrlReqChks:
        startbit = 343
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgBrkElectcCtrlReqCntr:
        startbit = 351
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgBrkElectcCtrlReqReq:
        startbit = 347
        length = 2
        sig_byteorder = 'Motorola'

    class isPrkgStandstillReqChks:
        startbit = 359
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgStandstillReqCntr:
        startbit = 367
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgStandstillReqReqSts1:
        startbit = 363
        length = 1
        sig_byteorder = 'Motorola'

    class isPrkgAccrOvrdnCtrlReqgrpChks:
        startbit = 327
        length = 8
        sig_byteorder = 'Motorola'

    class isPrkgAccrOvrdnCtrlReqgrpCntr:
        startbit = 335
        length = 4
        sig_byteorder = 'Motorola'

    class isPrkgAccrOvrdnCtrlReqgrpPrkgAccrOvrdnCtrlReq:
        startbit = 331
        length = 1
        sig_byteorder = 'Motorola'

    class isSteerReInhibReqChks:
        startbit = 383
        length = 8
        sig_byteorder = 'Motorola'

    class isSteerReInhibReqCntr:
        startbit = 391
        length = 4
        sig_byteorder = 'Motorola'

    class isSteerReInhibReqAD4RWSInhibReq:
        startbit = 387
        length = 2
        sig_byteorder = 'Motorola'

class PASZCUCANFD1Fr19:
    msg_name = 'PASZCUCANFD1Fr19'
    # id=0x451 chn=0 len=64
    sig_group_dict = {'EngRunngReqByParkAssi_ADCU1_ZCUD8': ['isEngRunngReqByParkAssiChks_1_Chks', 'isEngRunngReqByParkAssiCntr_1_Cntr', 'isEngRunngReqByParkAssi1_1']}
    sig_group_dataid_dict = {'EngRunngReqByParkAssi_ADCU1_ZCUD8': 15}
    e2e_profile_dict = {'EngRunngReqByParkAssi_ADCU1_ZCUD8': 'PROFILE_G'}
    e2e_config_dict = {'EngRunngReqByParkAssi_ADCU1_ZCUD8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isEngRunngReqByParkAssiChks_1_Chks:
        startbit = 15
        length = 8
        sig_byteorder = 'Motorola'

    class isEngRunngReqByParkAssiCntr_1_Cntr:
        startbit = 23
        length = 4
        sig_byteorder = 'Motorola'

    class isEngRunngReqByParkAssi1_1:
        startbit = 19
        length = 2
        sig_byteorder = 'Motorola'

class DhuZCUCANFD1Fr18:
    msg_name = 'DhuZCUCANFD1Fr18'
    # id=0x270 chn=0 len=64
    sig_group_dict = {'HandsOnDetection_HOD_ADCU11': ['isHandsOnDetectionChks', 'isHandsOnDetectionCntr', 'isHandsOnDetectionErrorStatus', 'isHandsOnDetectionHandsOnStatus']}
    sig_group_dataid_dict = {'HandsOnDetection_HOD_ADCU11': 3001}
    e2e_profile_dict = {'HandsOnDetection_HOD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'HandsOnDetection_HOD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isHandsOnDetectionChks:
        startbit = 47
        length = 8
        sig_byteorder = 'Motorola'

    class isHandsOnDetectionCntr:
        startbit = 55
        length = 4
        sig_byteorder = 'Motorola'

    class isHandsOnDetectionErrorStatus:
        startbit = 51
        length = 3
        sig_byteorder = 'Motorola'

    class isHandsOnDetectionHandsOnStatus:
        startbit = 48
        length = 2
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr07:
    msg_name = 'ZcudZCUCANFD1Fr07'
    # id=0x1F1 chn=0 len=64
    sig_group_dict = {'ExtrLtgSts_ZCUD_ADCU11': ['isExtrLtgStsAFS_0', 'isExtrLtgStsAHBC_0', 'isExtrLtgStsAHL_0', 'isExtrLtgStsAllWL_0', 'isExtrLtgStsApproach_0', 'isExtrLtgStsCntr_0_Cntr', 'isExtrLtgStsCornrgLi_0', 'isExtrLtgStsChks_0_Chks', 'isExtrLtgStsDBL_0', 'isExtrLtgStsDRL_0', 'isExtrLtgStsFlash_0', 'isExtrLtgStsFrntFog_0', 'isExtrLtgStsGoodbye_0', 'isExtrLtgStsHiBeam_0', 'isExtrLtgStsHomeSafe_0', 'isExtrLtgStsHWL_0', 'isExtrLtgStsLoBeam_0', 'isExtrLtgStsLtgShow_0', 'isExtrLtgStsPosLiFrnt_0', 'isExtrLtgStsPosLiRe_0', 'isExtrLtgStsReFog_0', 'isExtrLtgStsReverseLi_0', 'isExtrLtgStsStopLi_0', 'isExtrLtgStsTurnIndrLe_0', 'isExtrLtgStsTurnIndrRi_0', 'isExtrLtgStsWelcome_0'], 'GVMCVehCtrlrSts_ZCUD_ADCU11': ['isGVMCVehCtrlrStsChks', 'isGVMCVehCtrlrStsCtrlrSts', 'isGVMCVehCtrlrStsCntr']}
    sig_group_dataid_dict = {'ExtrLtgSts_ZCUD_ADCU11': 1100, 'GVMCVehCtrlrSts_ZCUD_ADCU11': 6777}
    e2e_profile_dict = {'ExtrLtgSts_ZCUD_ADCU11': 'PROFILE_G', 'GVMCVehCtrlrSts_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'ExtrLtgSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'GVMCVehCtrlrSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isExtrLtgStsAFS_0:
        startbit = 71
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsAHBC_0:
        startbit = 69
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsAHL_0:
        startbit = 67
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsAllWL_0:
        startbit = 65
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsApproach_0:
        startbit = 79
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsCntr_0_Cntr:
        startbit = 77
        length = 4
        sig_byteorder = 'Motorola'

    class isExtrLtgStsCornrgLi_0:
        startbit = 73
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsChks_0_Chks:
        startbit = 87
        length = 8
        sig_byteorder = 'Motorola'

    class isExtrLtgStsDBL_0:
        startbit = 95
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsDRL_0:
        startbit = 93
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsFlash_0:
        startbit = 91
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsFrntFog_0:
        startbit = 89
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsGoodbye_0:
        startbit = 103
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsHiBeam_0:
        startbit = 101
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsHomeSafe_0:
        startbit = 99
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsHWL_0:
        startbit = 97
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsLoBeam_0:
        startbit = 111
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsLtgShow_0:
        startbit = 109
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsPosLiFrnt_0:
        startbit = 107
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsPosLiRe_0:
        startbit = 105
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsReFog_0:
        startbit = 119
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsReverseLi_0:
        startbit = 117
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsStopLi_0:
        startbit = 115
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsTurnIndrLe_0:
        startbit = 113
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsTurnIndrRi_0:
        startbit = 127
        length = 2
        sig_byteorder = 'Motorola'

    class isExtrLtgStsWelcome_0:
        startbit = 125
        length = 2
        sig_byteorder = 'Motorola'

    class isGVMCVehCtrlrStsChks:
        startbit = 365
        length = 8
        sig_byteorder = 'Motorola'

    class isGVMCVehCtrlrStsCtrlrSts:
        startbit = 373
        length = 8
        sig_byteorder = 'Motorola'

    class isGVMCVehCtrlrStsCntr:
        startbit = 381
        length = 4
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr04:
    msg_name = 'ZcudZCUCANFD1Fr04'
    # id=0x81 chn=0 len=64
    sig_group_dict = {'AsyALgtCtrlModCfmd_ZCUD_ADCU11': ['isAsyALgtCtrlModCfmdChks', 'isAsyALgtCtrlModCfmdAsyALgtCtrlMod1', 'isAsyALgtCtrlModCfmdCntr'], 'BMXSSysSts_ZCUD_ADCU11': ['isBMXSSysStsChks', 'isBMXSSysStsCntr', 'isBMXSSysStsBMXSSts', 'isBMXSSysStsBMXSBlowoutLeFrntQf', 'isBMXSSysStsBMXSBlowoutLeREQf', 'isBMXSSysStsBMXSBlowoutRiFrntQf', 'isBMXSSysStsBMXSBlowoutRiReQf', 'isBMXSSysStsBMXSBlowoutLeFrnt', 'isBMXSSysStsBMXSBlowoutLeRE', 'isBMXSSysStsBMXSBlowoutRiFrnt', 'isBMXSSysStsBMXSBlowoutRiRe'], 'PVMCVehCtrlSts1_ZCUD_ADCU11': ['isPVMCVehCtrlSts1Cntr', 'isPVMCVehCtrlSts1Chks', 'isPVMCVehCtrlSts1AEBFctSts', 'isPVMCVehCtrlSts1BMxSFctSts', 'isPVMCVehCtrlSts1CoreFctSts', 'isPVMCVehCtrlSts1E2EFctSts', 'isPVMCVehCtrlSts1ManDriftModFctSts', 'isPVMCVehCtrlSts1OffTrackInhbnInAFctSts', 'isPVMCVehCtrlSts1PwrAssiDriftModFctSts', 'isPVMCVehCtrlSts1RWSAgActrSts', 'isPVMCVehCtrlSts1SideWindPreFctSts', 'isPVMCVehCtrlSts1SideWindStabyFctSts', 'isPVMCVehCtrlSts1SplitMueFctSts', 'isPVMCVehCtrlSts1SteerAssiDriftModFctSts', 'isPVMCVehCtrlSts1TrackModFctSts'], 'PVMCVehCtrlSts3_ZCUD_ADCU11': ['isPVMCVehCtrlSts3Chks', 'isPVMCVehCtrlSts3Cntr', 'isPVMCVehCtrlSts3EarlyWarnAndDynCtrlFctSts', 'isPVMCVehCtrlSts3GetOutOfStuckFctSts', 'isPVMCVehCtrlSts3OffRoadCrsCtrlFctSts', 'isPVMCVehCtrlSts3RoadTypAndFricDetnFctSts', 'isPVMCVehCtrlSts3TVCPrpsnDistbnFrntReFctSts', 'isPVMCVehCtrlSts3VehRollStabyFctSts'], 'VDSWVehCtrlSts_ZCUD_ADCU11': ['isVDSWVehCtrlStsCntr', 'isVDSWVehCtrlStsChks', 'isVDSWVehCtrlStsPilotFctSts', 'isVDSWVehCtrlStsPrkgFctSts']}
    sig_group_dataid_dict = {'AsyALgtCtrlModCfmd_ZCUD_ADCU11': 1046, 'BMXSSysSts_ZCUD_ADCU11': 6787, 'PVMCVehCtrlSts1_ZCUD_ADCU11': 6857, 'PVMCVehCtrlSts3_ZCUD_ADCU11': 6859, 'VDSWVehCtrlSts_ZCUD_ADCU11': 9826}
    e2e_profile_dict = {'AsyALgtCtrlModCfmd_ZCUD_ADCU11': 'PROFILE_G', 'BMXSSysSts_ZCUD_ADCU11': 'PROFILE_G', 'PVMCVehCtrlSts1_ZCUD_ADCU11': 'PROFILE_G', 'PVMCVehCtrlSts3_ZCUD_ADCU11': 'PROFILE_G', 'VDSWVehCtrlSts_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'AsyALgtCtrlModCfmd_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'BMXSSysSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PVMCVehCtrlSts1_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PVMCVehCtrlSts3_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDSWVehCtrlSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAsyALgtCtrlModCfmdChks:
        startbit = 23
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyALgtCtrlModCfmdAsyALgtCtrlMod1:
        startbit = 31
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyALgtCtrlModCfmdCntr:
        startbit = 27
        length = 4
        sig_byteorder = 'Motorola'

    class isBMXSSysStsChks:
        startbit = 103
        length = 8
        sig_byteorder = 'Motorola'

    class isBMXSSysStsCntr:
        startbit = 111
        length = 4
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSSts:
        startbit = 107
        length = 3
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutLeFrntQf:
        startbit = 104
        length = 2
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutLeREQf:
        startbit = 118
        length = 2
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutRiFrntQf:
        startbit = 116
        length = 2
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutRiReQf:
        startbit = 114
        length = 2
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutLeFrnt:
        startbit = 112
        length = 1
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutLeRE:
        startbit = 127
        length = 1
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutRiFrnt:
        startbit = 126
        length = 1
        sig_byteorder = 'Motorola'

    class isBMXSSysStsBMXSBlowoutRiRe:
        startbit = 125
        length = 1
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1Cntr:
        startbit = 267
        length = 4
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1Chks:
        startbit = 279
        length = 8
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1AEBFctSts:
        startbit = 287
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1BMxSFctSts:
        startbit = 284
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1CoreFctSts:
        startbit = 281
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1E2EFctSts:
        startbit = 294
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1ManDriftModFctSts:
        startbit = 291
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1OffTrackInhbnInAFctSts:
        startbit = 288
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1PwrAssiDriftModFctSts:
        startbit = 301
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1RWSAgActrSts:
        startbit = 298
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1SideWindPreFctSts:
        startbit = 311
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1SideWindStabyFctSts:
        startbit = 308
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1SplitMueFctSts:
        startbit = 305
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1SteerAssiDriftModFctSts:
        startbit = 318
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts1TrackModFctSts:
        startbit = 315
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3Chks:
        startbit = 327
        length = 8
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3Cntr:
        startbit = 335
        length = 4
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3EarlyWarnAndDynCtrlFctSts:
        startbit = 331
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3GetOutOfStuckFctSts:
        startbit = 328
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3OffRoadCrsCtrlFctSts:
        startbit = 341
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3RoadTypAndFricDetnFctSts:
        startbit = 338
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3TVCPrpsnDistbnFrntReFctSts:
        startbit = 351
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts3VehRollStabyFctSts:
        startbit = 348
        length = 3
        sig_byteorder = 'Motorola'

    class isVDSWVehCtrlStsCntr:
        startbit = 219
        length = 4
        sig_byteorder = 'Motorola'

    class isVDSWVehCtrlStsChks:
        startbit = 231
        length = 8
        sig_byteorder = 'Motorola'

    class isVDSWVehCtrlStsPilotFctSts:
        startbit = 239
        length = 3
        sig_byteorder = 'Motorola'

    class isVDSWVehCtrlStsPrkgFctSts:
        startbit = 236
        length = 3
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr03:
    msg_name = 'ZcudZCUCANFD1Fr03'
    # id=0x353 chn=0 len=64
    sig_group_dict = {'SuspFailrSts_ZCUD_ADCU11': ['isSuspFailrStsTypQf', 'isSuspFailrStsChks', 'isSuspFailrStsCntr', 'isSuspFailrStsSuspFailrSts']}
    sig_group_dataid_dict = {'SuspFailrSts_ZCUD_ADCU11': 90}
    e2e_profile_dict = {'SuspFailrSts_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'SuspFailrSts_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isSuspFailrStsTypQf:
        startbit = 49
        length = 2
        sig_byteorder = 'Motorola'

    class isSuspFailrStsChks:
        startbit = 63
        length = 8
        sig_byteorder = 'Motorola'

    class isSuspFailrStsCntr:
        startbit = 71
        length = 4
        sig_byteorder = 'Motorola'

    class isSuspFailrStsSuspFailrSts:
        startbit = 67
        length = 3
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1ResdFr01:
    msg_name = 'ZcudZCUCANFD1ResdFr01'
    # id=0x134 chn=0 len=64
    sig_group_dict = {'ZCUDMResdSig28Safety_ZCUD_ADCU11': ['isZCUDMResdSig28SafetyCntr', 'isZCUDMResdSig28SafetyChks', 'isZCUDMResdSig28SafetyUInt32']}
    sig_group_dataid_dict = {'ZCUDMResdSig28Safety_ZCUD_ADCU11': 8101}
    e2e_profile_dict = {'ZCUDMResdSig28Safety_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'ZCUDMResdSig28Safety_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isZCUDMResdSig28SafetyCntr:
        startbit = 467
        length = 4
        sig_byteorder = 'Motorola'

    class isZCUDMResdSig28SafetyChks:
        startbit = 479
        length = 8
        sig_byteorder = 'Motorola'

    class isZCUDMResdSig28SafetyUInt32:
        startbit = 487
        length = 32
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1Fr06:
    msg_name = 'ZcudZCUCANFD1Fr06'
    # id=0x243 chn=0 len=64
    sig_group_dict = {'PVMCVehCtrlSts2_ZCUD_ADCU11': ['isPVMCVehCtrlSts2Chks', 'isPVMCVehCtrlSts2Cntr', 'isPVMCVehCtrlSts2ActrTarFctSts', 'isPVMCVehCtrlSts2BbWBackUpFctSts', 'isPVMCVehCtrlSts2BrkDecelActrSts', 'isPVMCVehCtrlSts2BrkDiscClngFctSts', 'isPVMCVehCtrlSts2BrkTqDeltaFctSts', 'isPVMCVehCtrlSts2CrabMovgFctSts', 'isPVMCVehCtrlSts2FloatingDrvgFctSts', 'isPVMCVehCtrlSts2LowSpdStrFctSts', 'isPVMCVehCtrlSts2SbWBackUpLatFctSts', 'isPVMCVehCtrlSts2SbWBackUpLgtFctSts', 'isPVMCVehCtrlSts2SeVdcFctSts', 'isPVMCVehCtrlSts2TankTurnFctSts', 'isPVMCVehCtrlSts2VDSWFctSts', 'isPVMCVehCtrlSts2VdswSpdLimFctSts', 'isPVMCVehCtrlSts2ViolentModFctSts', 'isPVMCVehCtrlSts2VseFctSts'], 'PVMCVehCtrlSts4_ZCUD_ADCU11': ['isPVMCVehCtrlSts4Chks', 'isPVMCVehCtrlSts4Cntr', 'isPVMCVehCtrlSts4ACCFctSts', 'isPVMCVehCtrlSts4BrkTqFrntLeActrSts', 'isPVMCVehCtrlSts4BrkTqFrntRiActrSts', 'isPVMCVehCtrlSts4BrkTqReLeActrSts', 'isPVMCVehCtrlSts4BrkTqReRiActrSts', 'isPVMCVehCtrlSts4BrkTqTotActrSts', 'isPVMCVehCtrlSts4PCASPreFctSts', 'isPVMCVehCtrlSts4EmgyBrkActrSts', 'isPVMCVehCtrlSts4EpbActrSts', 'isPVMCVehCtrlSts4FWSAgActrSts', 'isPVMCVehCtrlSts4FWSTqActrSts', 'isPVMCVehCtrlSts4PCASFctSts', 'isPVMCVehCtrlSts4SpdLimFctSts']}
    sig_group_dataid_dict = {'PVMCVehCtrlSts2_ZCUD_ADCU11': 6858, 'PVMCVehCtrlSts4_ZCUD_ADCU11': 6860}
    e2e_profile_dict = {'PVMCVehCtrlSts2_ZCUD_ADCU11': 'PROFILE_G', 'PVMCVehCtrlSts4_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'PVMCVehCtrlSts2_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'PVMCVehCtrlSts4_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isPVMCVehCtrlSts2Chks:
        startbit = 239
        length = 8
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2Cntr:
        startbit = 247
        length = 4
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2ActrTarFctSts:
        startbit = 243
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2BbWBackUpFctSts:
        startbit = 240
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2BrkDecelActrSts:
        startbit = 253
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2BrkDiscClngFctSts:
        startbit = 250
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2BrkTqDeltaFctSts:
        startbit = 263
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2CrabMovgFctSts:
        startbit = 260
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2FloatingDrvgFctSts:
        startbit = 257
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2LowSpdStrFctSts:
        startbit = 270
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2SbWBackUpLatFctSts:
        startbit = 267
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2SbWBackUpLgtFctSts:
        startbit = 264
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2SeVdcFctSts:
        startbit = 277
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2TankTurnFctSts:
        startbit = 274
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2VDSWFctSts:
        startbit = 287
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2VdswSpdLimFctSts:
        startbit = 284
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2ViolentModFctSts:
        startbit = 281
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts2VseFctSts:
        startbit = 294
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4Chks:
        startbit = 311
        length = 8
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4Cntr:
        startbit = 319
        length = 4
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4ACCFctSts:
        startbit = 315
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4BrkTqFrntLeActrSts:
        startbit = 312
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4BrkTqFrntRiActrSts:
        startbit = 325
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4BrkTqReLeActrSts:
        startbit = 322
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4BrkTqReRiActrSts:
        startbit = 335
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4BrkTqTotActrSts:
        startbit = 332
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4PCASPreFctSts:
        startbit = 329
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4EmgyBrkActrSts:
        startbit = 342
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4EpbActrSts:
        startbit = 339
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4FWSAgActrSts:
        startbit = 336
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4FWSTqActrSts:
        startbit = 349
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4PCASFctSts:
        startbit = 346
        length = 3
        sig_byteorder = 'Motorola'

    class isPVMCVehCtrlSts4SpdLimFctSts:
        startbit = 359
        length = 3
        sig_byteorder = 'Motorola'

class ZcudZCUCANFD1ResdFr03:
    msg_name = 'ZcudZCUCANFD1ResdFr03'
    # id=0x1C8 chn=0 len=64
    sig_group_dict = {'VDCUChassisResdSig1_ZCUD_ADCU11': ['isVDCUChassisResdSig1SafetyUInt16', 'isVDCUChassisResdSig1SafetyChks', 'isVDCUChassisResdSig1SafetyCntr', 'isVDCUChassisResdSig1SafetyUInt4'], 'VDCUChassisResdSig2_ZCUD_ADCU11': ['isVDCUChassisResdSig2SafetyUInt16', 'isVDCUChassisResdSig2SafetyChks', 'isVDCUChassisResdSig2SafetyCntr', 'isVDCUChassisResdSig2SafetyUInt4'], 'VDCUChassisResdSig3_ZCUD_ADCU11': ['isVDCUChassisResdSig3SafetyUInt16', 'isVDCUChassisResdSig3SafetyChks', 'isVDCUChassisResdSig3SafetyCntr', 'isVDCUChassisResdSig3SafetyUInt4'], 'VDCUChassisResdSig4_ZCUD_ADCU11': ['isVDCUChassisResdSig4SafetyUInt16', 'isVDCUChassisResdSig4SafetyChks', 'isVDCUChassisResdSig4SafetyCntr', 'isVDCUChassisResdSig4SafetyUInt4'], 'VDCUChassisResdSig5_ZCUD_ADCU11': ['isVDCUChassisResdSig5SafetyUInt16', 'isVDCUChassisResdSig5SafetyChks', 'isVDCUChassisResdSig5SafetyCntr', 'isVDCUChassisResdSig5SafetyUInt4'], 'VDCUChassisCANFD2ResdSig1_ZCUD_ADCU11': ['isVDCUChassisCANFD2ResdSig1SafetyUInt16', 'isVDCUChassisCANFD2ResdSig1SafetyChks', 'isVDCUChassisCANFD2ResdSig1SafetyCntr', 'isVDCUChassisCANFD2ResdSig1SafetyUInt4'], 'VDCUChassisCANFD2ResdSig2_ZCUD_ADCU11': ['isVDCUChassisCANFD2ResdSig2SafetyUInt16', 'isVDCUChassisCANFD2ResdSig2SafetyChks', 'isVDCUChassisCANFD2ResdSig2SafetyCntr', 'isVDCUChassisCANFD2ResdSig2SafetyUInt4'], 'VDCUChassisCANFD2ResdSig3_ZCUD_ADCU11': ['isVDCUChassisCANFD2ResdSig3SafetyUInt16', 'isVDCUChassisCANFD2ResdSig3SafetyChks', 'isVDCUChassisCANFD2ResdSig3SafetyCntr', 'isVDCUChassisCANFD2ResdSig3SafetyUInt4'], 'VDCUChassisCANFD2ResdSig4_ZCUD_ADCU11': ['isVDCUChassisCANFD2ResdSig4SafetyUInt16', 'isVDCUChassisCANFD2ResdSig4SafetyChks', 'isVDCUChassisCANFD2ResdSig4SafetyCntr', 'isVDCUChassisCANFD2ResdSig4SafetyUInt4']}
    sig_group_dataid_dict = {'VDCUChassisResdSig1_ZCUD_ADCU11': 6615, 'VDCUChassisResdSig2_ZCUD_ADCU11': 6616, 'VDCUChassisResdSig3_ZCUD_ADCU11': 6617, 'VDCUChassisResdSig4_ZCUD_ADCU11': 6618, 'VDCUChassisResdSig5_ZCUD_ADCU11': 6619, 'VDCUChassisCANFD2ResdSig1_ZCUD_ADCU11': 6620, 'VDCUChassisCANFD2ResdSig2_ZCUD_ADCU11': 6621, 'VDCUChassisCANFD2ResdSig3_ZCUD_ADCU11': 6622, 'VDCUChassisCANFD2ResdSig4_ZCUD_ADCU11': 6623}
    e2e_profile_dict = {'VDCUChassisResdSig1_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisResdSig2_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisResdSig3_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisResdSig4_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisResdSig5_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisCANFD2ResdSig1_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisCANFD2ResdSig2_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisCANFD2ResdSig3_ZCUD_ADCU11': 'PROFILE_G', 'VDCUChassisCANFD2ResdSig4_ZCUD_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'VDCUChassisResdSig1_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisResdSig2_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisResdSig3_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisResdSig4_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisResdSig5_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisCANFD2ResdSig1_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisCANFD2ResdSig2_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisCANFD2ResdSig3_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'VDCUChassisCANFD2ResdSig4_ZCUD_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isVDCUChassisResdSig1SafetyUInt16:
        startbit = 135
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig1SafetyChks:
        startbit = 151
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig1SafetyCntr:
        startbit = 159
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig1SafetyUInt4:
        startbit = 155
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig2SafetyUInt16:
        startbit = 167
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig2SafetyChks:
        startbit = 183
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig2SafetyCntr:
        startbit = 191
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig2SafetyUInt4:
        startbit = 187
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig3SafetyUInt16:
        startbit = 199
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig3SafetyChks:
        startbit = 215
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig3SafetyCntr:
        startbit = 223
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig3SafetyUInt4:
        startbit = 219
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig4SafetyUInt16:
        startbit = 231
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig4SafetyChks:
        startbit = 247
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig4SafetyCntr:
        startbit = 255
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig4SafetyUInt4:
        startbit = 251
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig5SafetyUInt16:
        startbit = 263
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig5SafetyChks:
        startbit = 279
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig5SafetyCntr:
        startbit = 287
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisResdSig5SafetyUInt4:
        startbit = 283
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig1SafetyUInt16:
        startbit = 7
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig1SafetyChks:
        startbit = 23
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig1SafetyCntr:
        startbit = 31
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig1SafetyUInt4:
        startbit = 27
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig2SafetyUInt16:
        startbit = 39
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig2SafetyChks:
        startbit = 55
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig2SafetyCntr:
        startbit = 63
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig2SafetyUInt4:
        startbit = 59
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig3SafetyUInt16:
        startbit = 71
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig3SafetyChks:
        startbit = 87
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig3SafetyCntr:
        startbit = 95
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig3SafetyUInt4:
        startbit = 91
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig4SafetyUInt16:
        startbit = 103
        length = 16
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig4SafetyChks:
        startbit = 119
        length = 8
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig4SafetyCntr:
        startbit = 127
        length = 4
        sig_byteorder = 'Motorola'

    class isVDCUChassisCANFD2ResdSig4SafetyUInt4:
        startbit = 123
        length = 4
        sig_byteorder = 'Motorola'

class AdcuZCUCANFD1Fr19:
    msg_name = 'AdcuZCUCANFD1Fr19'
    # id=0x226 chn=0 len=64
    sig_group_dict = {'AsyD2DMode_ADCU1_BCM8': ['isAsyD2DModeChks_0_Chks', 'isAsyD2DModeCntr_0_Cntr', 'isAsyD2DModeD2DMode_0']}
    sig_group_dataid_dict = {'AsyD2DMode_ADCU1_BCM8': 3849}
    e2e_profile_dict = {'AsyD2DMode_ADCU1_BCM8': 'PROFILE_G'}
    e2e_config_dict = {'AsyD2DMode_ADCU1_BCM8': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isAsyD2DModeChks_0_Chks:
        startbit = 431
        length = 8
        sig_byteorder = 'Motorola'

    class isAsyD2DModeCntr_0_Cntr:
        startbit = 439
        length = 4
        sig_byteorder = 'Motorola'

    class isAsyD2DModeD2DMode_0:
        startbit = 435
        length = 4
        sig_byteorder = 'Motorola'

class DimZCUCANFD1Fr03:
    msg_name = 'DimZCUCANFD1Fr03'
    # id=0x125 chn=0 len=64
    sig_group_dict = {'SftySigGroupFromHmiSafe1_DHU_ADCU11': ['isSftySigGroupFromHmiSafe1SftySigGroupFromHmiSafeChks', 'isSftySigGroupFromHmiSafe1SftySigGroupFromHmiSafeCntr', 'isSftySigGroupFromHmiSafe1SftyHmiDend', 'isSftySigGroupFromHmiSafe1SftyHmiEna', 'isSftySigGroupFromHmiSafe1SftySigFaildDetdByHmi'], 'DrvrACCFctDeactvnReq_DHU_ADCU11': ['isDrvrACCFctDeactvnReqChks', 'isDrvrACCFctDeactvnReqCntr', 'isDrvrACCFctDeactvnReqSts']}
    sig_group_dataid_dict = {'SftySigGroupFromHmiSafe1_DHU_ADCU11': 28, 'DrvrACCFctDeactvnReq_DHU_ADCU11': 8514}
    e2e_profile_dict = {'SftySigGroupFromHmiSafe1_DHU_ADCU11': 'PROFILE_G', 'DrvrACCFctDeactvnReq_DHU_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'SftySigGroupFromHmiSafe1_DHU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}, 'DrvrACCFctDeactvnReq_DHU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isSftySigGroupFromHmiSafe1SftySigGroupFromHmiSafeChks:
        startbit = 111
        length = 8
        sig_byteorder = 'Motorola'

    class isSftySigGroupFromHmiSafe1SftySigGroupFromHmiSafeCntr:
        startbit = 119
        length = 4
        sig_byteorder = 'Motorola'

    class isSftySigGroupFromHmiSafe1SftyHmiDend:
        startbit = 115
        length = 2
        sig_byteorder = 'Motorola'

    class isSftySigGroupFromHmiSafe1SftyHmiEna:
        startbit = 113
        length = 2
        sig_byteorder = 'Motorola'

    class isSftySigGroupFromHmiSafe1SftySigFaildDetdByHmi:
        startbit = 127
        length = 2
        sig_byteorder = 'Motorola'

    class isDrvrACCFctDeactvnReqChks:
        startbit = 95
        length = 8
        sig_byteorder = 'Motorola'

    class isDrvrACCFctDeactvnReqCntr:
        startbit = 103
        length = 4
        sig_byteorder = 'Motorola'

    class isDrvrACCFctDeactvnReqSts:
        startbit = 99
        length = 1
        sig_byteorder = 'Motorola'

class DhuZCUCANFD1ResdFr01:
    msg_name = 'DhuZCUCANFD1ResdFr01'
    # id=0x181 chn=0 len=64
    sig_group_dict = {'DHUResdSig14Safety_DHU_ADCU11': ['isDHUResdSig14SafetyCntr', 'isDHUResdSig14SafetyChks', 'isDHUResdSig14SafetyUInt32']}
    sig_group_dataid_dict = {'DHUResdSig14Safety_DHU_ADCU11': 8519}
    e2e_profile_dict = {'DHUResdSig14Safety_DHU_ADCU11': 'PROFILE_G'}
    e2e_config_dict = {'DHUResdSig14Safety_DHU_ADCU11': {'ByteOffset': 0, 'DataLengthBits': 0, 'CRCOffsetBits': 0, 'CounterOffsetBits': 8, 'DataIDMode': 0, 'DataIDList': [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]}}

    class isDHUResdSig14SafetyCntr:
        startbit = 459
        length = 4
        sig_byteorder = 'Motorola'

    class isDHUResdSig14SafetyChks:
        startbit = 471
        length = 8
        sig_byteorder = 'Motorola'

    class isDHUResdSig14SafetyUInt32:
        startbit = 479
        length = 32
        sig_byteorder = 'Motorola'
