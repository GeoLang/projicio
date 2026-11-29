import subprocess
import sys
from pathlib import Path

OUT = Path(sys.argv[1])

PARAMETERS = (
    'PARAMETER["X-axis translation",-84.68,LENGTHUNIT["millimetre",0.001],ID["EPSG",8605]],'
    'PARAMETER["Y-axis translation",-19.42,LENGTHUNIT["millimetre",0.001],ID["EPSG",8606]],'
    'PARAMETER["Z-axis translation",32.01,LENGTHUNIT["millimetre",0.001],ID["EPSG",8607]],'
    'PARAMETER["X-axis rotation",-0.4254,ANGLEUNIT["milliarc-second",4.84813681109536E-09],ID["EPSG",8608]],'
    'PARAMETER["Y-axis rotation",2.2578,ANGLEUNIT["milliarc-second",4.84813681109536E-09],ID["EPSG",8609]],'
    'PARAMETER["Z-axis rotation",2.4015,ANGLEUNIT["milliarc-second",4.84813681109536E-09],ID["EPSG",8610]],'
    'PARAMETER["Scale difference",9.71,SCALEUNIT["parts per billion",1E-09],ID["EPSG",8611]],'
    'PARAMETER["Rate of change of X-axis translation",1.42,LENGTHUNIT["millimetres per year",3.16887651727315E-11],ID["EPSG",1040]],'
    'PARAMETER["Rate of change of Y-axis translation",1.34,LENGTHUNIT["millimetres per year",3.16887651727315E-11],ID["EPSG",1041]],'
    'PARAMETER["Rate of change of Z-axis translation",0.9,LENGTHUNIT["millimetres per year",3.16887651727315E-11],ID["EPSG",1042]],'
    'PARAMETER["Rate of change of X-axis rotation",1.5461,ANGLEUNIT["milliarc-seconds per year",1.53631468932076E-16],ID["EPSG",1043]],'
    'PARAMETER["Rate of change of Y-axis rotation",1.182,ANGLEUNIT["milliarc-seconds per year",1.53631468932076E-16],ID["EPSG",1044]],'
    'PARAMETER["Rate of change of Z-axis rotation",1.1551,ANGLEUNIT["milliarc-seconds per year",1.53631468932076E-16],ID["EPSG",1045]],'
    'PARAMETER["Rate of change of Scale difference",0.109,SCALEUNIT["parts per billion per year",3.16887651727315E-17],ID["EPSG",1046]],'
    'PARAMETER["Parameter reference epoch",1994,TIMEUNIT["year",31556925.445],ID["EPSG",1047]]'
)

METHODS = {
    1054: ("Time-dependent Position Vector tfm (geog2D)", 8999, 4283),
    1055: ("Time-dependent Position Vector tfm (geog3D)", 7911, 4939),
    1057: ("Time-dependent Coordinate Frame rotation (geog2D)", 8999, 4283),
    1058: ("Time-dependent Coordinate Frame rotation (geog3D)", 7911, 4939),
}

INPUT = "-33.85 151.2 50 2025.0\n-12.46 130.84 120 2010.5\n-42.88 147.33 0 1994.0\n"


def wkt(code):
    return subprocess.run(
        ["projinfo", f"EPSG:{code}", "-o", "WKT2_2019", "--single-line", "-q"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()


for method_code, (name, source, target) in METHODS.items():
    operation = (
        f'COORDINATEOPERATION["synthetic {method_code}",SOURCECRS[{wkt(source)}],TARGETCRS[{wkt(target)}],'
        f'METHOD["{name}",ID["EPSG",{method_code}]],{PARAMETERS}]'
    )
    pipeline = subprocess.run(
        ["projinfo", operation, "-o", "PROJ", "--single-line", "-q"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    projjson = subprocess.run(
        ["projinfo", operation, "-o", "PROJJSON", "--single-line", "-q"],
        capture_output=True, text=True, check=True,
    ).stdout
    (OUT / f"method_{method_code}.json").write_text(projjson)
    (OUT / f"method_{method_code}.input.txt").write_text(INPUT)
    for flag, kind in (([], "cct_forward"), (["-I"], "cct_inverse")):
        source_rows = INPUT if kind == "cct_forward" else (OUT / f"method_{method_code}.cct_forward.txt").read_text()
        result = subprocess.run(
            ["cct", "-d", "12", *flag, *pipeline.split()],
            input=source_rows, capture_output=True, text=True, check=True,
        )
        (OUT / f"method_{method_code}.{kind}.txt").write_text(result.stdout)
