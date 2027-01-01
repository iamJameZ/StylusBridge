#include "canvaslauncher.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QProcessEnvironment>

CanvasLauncher::CanvasLauncher(QObject *parent)
    : QObject(parent)
{
}

CanvasLauncher::~CanvasLauncher()
{
    stop();
}

bool CanvasLauncher::isRunning() const
{
    return m_process && m_process->state() != QProcess::NotRunning;
}

QString CanvasLauncher::executablePath() const
{
    const QString overridePath = qEnvironmentVariable("STYLUSBridge_CANVAS_BINARY");
    if (!overridePath.isEmpty()) {
        const QFileInfo info(overridePath);
        return info.isExecutable() ? info.absoluteFilePath() : QString();
    }
    const QString appDir = QCoreApplication::applicationDirPath();
    const QStringList candidates = {
        appDir + QStringLiteral("/excalidraw-rs"),
        appDir + QStringLiteral("/../libexec/stylusbridge/excalidraw-rs"),
        appDir + QStringLiteral("/../lib/stylusbridge/excalidraw-rs"),
        appDir + QStringLiteral("/../third_party/excalidraw-rs/target/release/excalidraw-rs")
    };
    for (const QString &candidate : candidates) {
        const QFileInfo info(candidate);
        if (info.isFile() && info.isExecutable()) return info.absoluteFilePath();
    }
    return QString();
}

void CanvasLauncher::setError(const QString &message)
{
    if (m_lastError == message) return;
    m_lastError = message;
    emit errorChanged(m_lastError);
}

void CanvasLauncher::cleanupProcess()
{
    if (!m_process) return;
    m_process->disconnect(this);
    m_process->deleteLater();
    m_process = nullptr;
}

bool CanvasLauncher::start(const QString &socketPath, const QString &initialFile, QString *error)
{
    if (isRunning()) return true;
    cleanupProcess();
    setError(QString());

#ifndef ENABLE_NATIVE_CANVAS
    Q_UNUSED(socketPath);
    Q_UNUSED(initialFile);
    const QString msg = QStringLiteral("This build was configured without ENABLE_NATIVE_CANVAS.");
    setError(msg);
    if (error) *error = msg;
    return false;
#else
    const QString program = executablePath();
    if (program.isEmpty()) {
        const QString msg = QStringLiteral("Native canvas binary (excalidraw-rs) was not found. "
                                           "Install it with ENABLE_NATIVE_CANVAS=ON or set STYLUSBridge_CANVAS_BINARY.");
        setError(msg);
        if (error) *error = msg;
        return false;
    }

    auto *process = new QProcess(this);
    m_process = process;
    m_stopping = false;
    connect(process, &QProcess::errorOccurred, this, &CanvasLauncher::onErrorOccurred);
    connect(process, QOverload<int, QProcess::ExitStatus>::of(&QProcess::finished),
            this, &CanvasLauncher::onFinished);
    QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
    env.insert(QStringLiteral("STYLUSB_COMPANION"), QStringLiteral("1"));
    env.insert(QStringLiteral("STYLUSB_THEME"), m_darkMode ? QStringLiteral("dark") : QStringLiteral("light"));
    process->setProcessEnvironment(env);
    process->setProcessChannelMode(QProcess::ForwardedErrorChannel);

    QStringList args;
    args << QStringLiteral("--stylusbridge") << socketPath;
    if (!initialFile.isEmpty()) args << initialFile;
    process->start(program, args);
    if (!process->waitForStarted(3000)) {
        const QString msg = QStringLiteral("Could not start native canvas (%1): %2")
            .arg(program, process->errorString());
        setError(msg);
        if (error) *error = msg;
        cleanupProcess();
        return false;
    }
    emit runningChanged();
    return true;
#endif
}

void CanvasLauncher::stop()
{
    if (!m_process) return;
    const bool wasRunning = isRunning();
    m_stopping = true;
    if (wasRunning) {
        m_process->terminate();
        if (!m_process->waitForFinished(3000)) {
            m_process->kill();
            m_process->waitForFinished(1000);
        }
    }
    cleanupProcess();
    m_stopping = false;
    if (wasRunning) emit runningChanged();
}

void CanvasLauncher::onErrorOccurred(QProcess::ProcessError error)
{
    if (error == QProcess::FailedToStart) {
        setError(QStringLiteral("Native canvas failed to start: %1")
                     .arg(m_process ? m_process->errorString() : QStringLiteral("unknown error")));
        cleanupProcess();
        emit runningChanged();
    } else if (!m_stopping) {
        setError(QStringLiteral("Native canvas process error: %1")
                     .arg(m_process ? m_process->errorString() : QStringLiteral("unknown error")));
    }
}

void CanvasLauncher::onFinished(int exitCode, QProcess::ExitStatus status)
{
    if (m_stopping) return;
    if (status == QProcess::CrashExit) {
        setError(QStringLiteral("Native canvas crashed."));
    } else if (exitCode != 0) {
        setError(QStringLiteral("Native canvas exited with code %1.").arg(exitCode));
    }
    cleanupProcess();
    emit runningChanged();
}
