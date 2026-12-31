#include <QtTest>
#include <QFile>
#include <QList>
#include <QMap>
#include <QPair>
#include <QTextStream>

#include "constants.h"
#include "packetdecoder.h"
#include "pressuretranslator.h"
#include "protocol.h"
#include "wificlient.h"

static QString fixturePath(const QString &name) {
    return QStringLiteral(GOLDEN_FIXTURE_DIR) + "/" + name;
}

static QList<QPair<QString, QString>> fixtureFields(const QString &name) {
    QFile file(fixturePath(name));
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) return {};
    QTextStream in(&file);
    QList<QPair<QString, QString>> fields;
    while (!in.atEnd()) {
        const QString line = in.readLine().trimmed();
        if (line.isEmpty() || line.startsWith('#')) continue;
        const int space = line.indexOf(' ');
        if (space < 0) continue;
        fields.append({line.left(space), line.mid(space + 1)});
    }
    return fields;
}

class TestGolden : public QObject
{
    Q_OBJECT

private:
    static PressureCurve namedCurve(const QString &name) {
        if (name == "linear") return PressureCurve();
        if (name == "soft") return PressureCurve::soft();
        if (name == "firm") return PressureCurve::firm();
        if (name == "sliders_30_12") return PressureCurve::fromSliders(30, 12);
        return PressureCurve();
    }

private slots:
    void wireGolden() {
        QFile file(fixturePath("wire.txt"));
        QVERIFY(file.open(QIODevice::ReadOnly | QIODevice::Text));
        QTextStream in(&file);
        while (!in.atEnd()) {
            const QString line = in.readLine().trimmed();
            if (line.isEmpty() || line.startsWith('#')) continue;
            const QStringList parts = line.split(' ', Qt::SkipEmptyParts);
            if (parts[0] == "packet") {
                QCOMPARE(parts.size(), 9);
                const PenPacket p{
                    uint8_t(parts[1].toUInt()), uint8_t(parts[2].toUInt()),
                    parts[3].toInt(), parts[4].toInt(), parts[5].toInt(),
                    parts[6].toInt(), parts[7].toInt(),
                };
                const QByteArray raw(reinterpret_cast<const char *>(&p), sizeof(p));
                QCOMPARE(raw.toHex(), parts[8].toLatin1());

                PacketDecoder decoder;
                int events = 0;
                decoder.onEvent = [&](AccessoryEventData &e) {
                    ++events;
                    QCOMPARE(e.toolType, int(p.toolType));
                    QCOMPARE(e.action, int(p.action));
                    QCOMPARE(e.x, p.x);
                    QCOMPARE(e.y, p.y);
                    QCOMPARE(e.tiltX, p.tiltX);
                    QCOMPARE(e.tiltY, p.tiltY);
                };
                const QByteArray bytes = QByteArray::fromHex(parts[8].toLatin1());
                decoder.feed(bytes.constData(), bytes.size());
                QCOMPARE(events, 1);
            } else if (parts[0] == "heartbeat") {
                QCOMPARE(parts.size(), 2);
                QCOMPARE(QByteArray(22, char(0x7f)).toHex(), parts[1].toLatin1());
            } else if (parts[0] == "tablet") {
                QCOMPARE(parts.size(), 4);
                const PenPacket p{TABLET_SIZE_TOOL_TYPE, 64, parts[1].toInt(), parts[2].toInt(), 0, 0, 0};
                const QByteArray raw(reinterpret_cast<const char *>(&p), sizeof(p));
                QCOMPARE(raw.toHex(), parts[3].toLatin1());
            } else {
                QFAIL(qPrintable("unknown wire fixture line: " + line));
            }
        }
    }

    void pressureGolden() {
        QFile file(fixturePath("pressure.txt"));
        QVERIFY(file.open(QIODevice::ReadOnly | QIODevice::Text));
        QTextStream in(&file);
        QMap<QString, PressureCurve> curves;
        while (!in.atEnd()) {
            const QString line = in.readLine().trimmed();
            if (line.isEmpty() || line.startsWith('#')) continue;
            if (line.startsWith("curve ")) {
                const QString rest = line.mid(6);
                const int space = rest.indexOf(' ');
                QVERIFY(space > 0);
                const QString name = rest.left(space);
                const QString serialized = rest.mid(space + 1);
                const PressureCurve expected = namedCurve(name);
                const PressureCurve parsed = PressureCurve::fromString(serialized);
                QVERIFY2(parsed == expected, qPrintable("curve " + name));
                QVERIFY2(PressureCurve::fromString(parsed.toString()) == parsed,
                         qPrintable("roundtrip " + name));
                curves.insert(name, parsed);
            } else if (line.startsWith("lut ")) {
                const QString name = line.mid(4).trimmed();
                QVERIFY(curves.contains(name));
                const QStringList values = in.readLine().split(' ', Qt::SkipEmptyParts);
                QCOMPARE(values.size(), 4097);
                const PressureCurve curve = curves.value(name);
                for (int i = 0; i <= 4096; ++i) {
                    const int actual =
                        static_cast<int>(curve.evaluate(i / 4096.0) * ABS_MAX_VAL);
                    QCOMPARE(actual, values[i].toInt());
                }
            } else {
                QFAIL(qPrintable("unknown pressure fixture line: " + line));
            }
        }
        QCOMPARE(curves.size(), 4);
    }

    void cryptoGolden() {
        const auto parsed = fixtureFields("crypto.txt");
        QVERIFY(!parsed.isEmpty());
        QMap<QString, QString> fields;
        for (const auto &field : parsed) fields.insert(field.first, field.second);
        const QString password = fields.value("password");
        const QByteArray tabletNonce = QByteArray::fromHex(fields.value("tablet_nonce").toLatin1());
        const QByteArray pcNonce = QByteArray::fromHex(fields.value("pc_nonce").toLatin1());
        QCOMPARE(WifiClient::proof(password, "pc", tabletNonce, pcNonce).toHex(),
                 fields.value("pc_proof").toLatin1());
        QCOMPARE(WifiClient::proof(password, "tablet", tabletNonce, pcNonce).toHex(),
                 fields.value("tablet_proof").toLatin1());
    }
};

QTEST_APPLESS_MAIN(TestGolden)
#include "test_golden.moc"
