package io.github.m4r1vs.heycomputer.update

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import io.github.m4r1vs.heycomputer.HeyComputerApp
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Runs the [AppUpdater] on an unmetered network: once a day, and after the phone has connected. */
class UpdateJobService : JobService() {
    private val runs = mutableMapOf<Int, Job>()

    override fun onStartJob(params: JobParameters): Boolean {
        val container = (application as HeyComputerApp).container
        val updater = container.appUpdater ?: return false
        val trigger = if (params.jobId == DAILY_JOB_ID) UpdateTrigger.DAILY else UpdateTrigger.CONNECTED
        runs[params.jobId] = container.applicationScope.launch {
            // A job may have started this process, before the enrollment is read.
            container.enrollmentStore.awaitLoaded()
            jobFinished(params, updater.run(trigger))
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        runs.remove(params.jobId)?.cancel()
        return true
    }

    companion object {
        private const val DAILY_JOB_ID = 1
        private const val CONNECTED_JOB_ID = 2

        // A deployment restarts the daemon before the new APK is signed.
        private val AFTER_CONNECT_MS = TimeUnit.MINUTES.toMillis(3)
        private val RETRY_MS = TimeUnit.MINUTES.toMillis(15)

        fun scheduleDaily(context: Context) = schedule(context, DAILY_JOB_ID) {
            setPeriodic(TimeUnit.DAYS.toMillis(1))
        }

        fun scheduleAfterConnect(context: Context) = schedule(context, CONNECTED_JOB_ID) {
            setMinimumLatency(AFTER_CONNECT_MS)
        }

        private fun schedule(context: Context, id: Int, timing: JobInfo.Builder.() -> Unit) {
            val scheduler = context.getSystemService(JobScheduler::class.java)
            // Scheduling again would stop a running job and restart the wait of a pending one.
            if (scheduler.getPendingJob(id) != null) return
            scheduler.schedule(
                JobInfo.Builder(id, ComponentName(context, UpdateJobService::class.java))
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                    .setBackoffCriteria(RETRY_MS, JobInfo.BACKOFF_POLICY_LINEAR)
                    .apply(timing)
                    .build(),
            )
        }
    }
}
