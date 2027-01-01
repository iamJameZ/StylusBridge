#ifndef CANVASLAUNCHER_H
#define CANVASLAUNCHER_H

#include <QObject>
#include <QProcess>
#include <QString>

class CanvasLauncher : public QObject
{
    Q_OBJECT
    Q_PROPERTY(bool running READ isRunning NOTIFY runningChanged)
public:
    explicit CanvasLauncher(QObject *parent = nullptr);
    ~CanvasLauncher() override;

    bool isRunning() const;
    QString lastError() const { return m_lastError; }
    QString executablePath() const;

    void setDarkMode(bool dark) { m_darkMode = dark; }
    bool start(const QString &socketPath, const QString &initialFile, QString *error = nullptr);
    void stop();

signals:
    void runningChanged();
    void errorChanged(const QString &message);

private slots:
    void onErrorOccurred(QProcess::ProcessError error);
    void onFinished(int exitCode, QProcess::ExitStatus status);

private:
    QProcess *m_process = nullptr;
    bool m_stopping = false;
    bool m_darkMode = false;
    QString m_lastError;

    void setError(const QString &message);
    void cleanupProcess();
};

#endif // CANVASLAUNCHER_H
