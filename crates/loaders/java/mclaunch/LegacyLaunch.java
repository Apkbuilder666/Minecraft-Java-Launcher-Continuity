package mclaunch;

import java.io.File;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.List;

/**
 * Starts Minecraft Alpha 1.2 - 1.6 with a jar mod (Risugami's ModLoader)
 * straight from the classpath, without LaunchWrapper.
 *
 * LaunchWrapper gives classes a "jar:" code source, but ModLoader turns its
 * own code source into a File to find the game jar, which fails with "URI is
 * not hierarchical". Loaded by the normal class loader the code source is a
 * plain file. Like LaunchWrapper, this points the game's static game-folder
 * field at --gameDir, then calls Minecraft.main(username, session).
 *
 * Build (Java 8 bytecode): javac --release 8 -d out mclaunch/LegacyLaunch.java
 *                          jar cf legacylaunch.jar -C out .
 */
public final class LegacyLaunch {
    public static void main(String[] args) throws Throwable {
        List<String> positional = new ArrayList<String>();
        File gameDir = null;
        String server = null;
        String port = null;
        for (int i = 0; i < args.length; i++) {
            String a = args[i];
            boolean hasValue = i + 1 < args.length && !args[i + 1].startsWith("--");
            if (a.equals("--gameDir") && hasValue) {
                gameDir = new File(args[++i]);
            } else if (a.equals("--server") && hasValue) {
                server = args[++i];
            } else if (a.equals("--port") && hasValue) {
                port = args[++i];
            } else if (a.startsWith("--")) {
                if (hasValue) {
                    i++;
                }
            } else {
                positional.add(a);
            }
        }

        Class<?> minecraft = Class.forName("net.minecraft.client.Minecraft");
        if (gameDir != null) {
            gameDir.mkdirs();
            for (Field f : minecraft.getDeclaredFields()) {
                if (Modifier.isStatic(f.getModifiers()) && f.getType() == File.class) {
                    f.setAccessible(true);
                    f.set(null, gameDir);
                    System.out.println("[mclaunch] game folder: " + gameDir);
                }
            }
        }

        List<String> out = new ArrayList<String>();
        out.add(positional.size() > 0 ? positional.get(0) : "Player");
        out.add(positional.size() > 1 ? positional.get(1) : "-");
        if (server != null) {
            out.add(port != null ? server + ":" + port : server);
        }
        Method main = minecraft.getMethod("main", String[].class);
        main.invoke(null, (Object) out.toArray(new String[0]));
    }
}
